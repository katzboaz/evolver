use std::sync::{Arc, Mutex};

use axum::{
    Router,
    extract::{Path, Query, State, WebSocketUpgrade, ws::{Message, WebSocket}},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Json,
};
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, broadcast, watch};
use tower_http::cors::{AllowOrigin, CorsLayer};

use evolver_core::config::EvolverConfig;
use evolver_core::db::ProjectDb;
use evolver_core::state::DaemonState;
use evolver_registry::registry::Registry;

use crate::orchestrator::{ControlSignal, DaemonEvent};

// ---------------------------------------------------------------------------
// AppState
// ---------------------------------------------------------------------------

/// Shared application state for all HTTP/WebSocket handlers.
///
/// `ProjectDb` and `Registry` use `rusqlite::Connection` internally, which is
/// not `Sync`. We wrap them in `Mutex` so that `AppState` satisfies the
/// `Send + Sync + Clone` bounds required by axum.
#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Mutex<ProjectDb>>,
    pub registry: Arc<Mutex<Registry>>,
    pub config: Arc<EvolverConfig>,
    pub state: Arc<RwLock<DaemonState>>,
    pub control_tx: watch::Sender<ControlSignal>,
    pub event_tx: broadcast::Sender<DaemonEvent>,
    pub project_name: String,
    pub project_path: String,
    pub port: u16,
    pub git: Arc<crate::git::GitManager>,
}

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct ActiveWorkerResponse {
    idea_id: String,
    title: String,
    progress: f32,
    pool: String,
    started_at: String,
}

#[derive(Serialize)]
struct StatusResponse {
    phase: String,
    generation: u32,
    active_workers: Vec<ActiveWorkerResponse>,
    is_running: bool,
    is_paused: bool,
    started_at: Option<String>,
    total_ideas_merged: u32,
    total_ideas_failed: u32,
    total_cost_usd: f64,
}

#[derive(Serialize)]
struct CommandResponse {
    ok: bool,
    message: String,
}

#[derive(Deserialize)]
struct PriorityRequest {
    priority: i32,
}

#[derive(Deserialize)]
struct AddIdeaRequest {
    title: String,
    description: String,
}

#[derive(Deserialize)]
struct SetSteeringRequest {
    axis: String,
    weight: u32,
}

#[derive(Deserialize)]
struct SetMergeModeRequest {
    mode: String,
}

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

pub fn router(state: AppState) -> Router {
    Router::new()
        // Commands
        .route("/run", post(handle_run))
        .route("/stop", post(handle_stop))
        .route("/pause", post(handle_pause))
        .route("/resume", post(handle_resume))
        // Info
        .route("/info", get(handle_info))
        // Queries
        .route("/status", get(handle_status))
        .route("/ideas", get(handle_list_ideas).post(handle_add_idea))
        .route("/ideas/{id}/priority", post(handle_set_priority))
        .route("/ideas/{id}/retry", post(handle_retry_idea))
        // Steering and merge control
        .route("/steering", get(handle_get_steering).put(handle_set_steering))
        .route("/merge-mode", get(handle_get_merge_mode).put(handle_set_merge_mode))
        .route("/merge-queue/{id}/approve", post(handle_approve_merge))
        .route("/merge-queue/{id}/reject", post(handle_reject_merge))
        .route("/registry/agents", get(handle_list_agents))
        .route("/registry/agents/{id}", get(handle_get_agent))
        .route("/registry/search", get(handle_search_agents))
        .route("/registry/lineage/{id}", get(handle_agent_lineage))
        // History
        .route("/history", get(handle_history))
        // Failures
        .route("/failures", get(handle_list_failures))
        // WebSocket
        .route("/ws", get(handle_ws_upgrade))
        .layer(
            CorsLayer::new()
                .allow_origin(AllowOrigin::predicate(|origin, _| {
                    if let Ok(s) = origin.to_str() {
                        s.starts_with("http://127.0.0.1") || s.starts_with("http://localhost")
                    } else {
                        false
                    }
                }))
                .allow_methods(tower_http::cors::Any)
                .allow_headers(tower_http::cors::Any),
        )
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Query handlers
// ---------------------------------------------------------------------------

async fn handle_info(State(state): State<AppState>) -> impl IntoResponse {
    Json(serde_json::json!({
        "project_name": state.project_name,
        "project_path": state.project_path,
        "port": state.port,
    }))
}

async fn handle_status(State(state): State<AppState>) -> Json<StatusResponse> {
    let daemon_state = state.state.read().await;
    let workers: Vec<ActiveWorkerResponse> = daemon_state
        .active_workers
        .iter()
        .map(|w| ActiveWorkerResponse {
            idea_id: w.idea_id.clone(),
            title: w.title.clone(),
            progress: w.progress,
            pool: w.pool.clone(),
            started_at: w.started_at.to_rfc3339(),
        })
        .collect();
    Json(StatusResponse {
        phase: format!("{:?}", daemon_state.phase),
        generation: daemon_state.current_generation,
        active_workers: workers,
        is_running: daemon_state.phase != evolver_core::types::Phase::Idle,
        is_paused: daemon_state.is_paused,
        started_at: daemon_state.started_at.map(|dt| dt.to_rfc3339()),
        total_ideas_merged: daemon_state.total_ideas_merged,
        total_ideas_failed: daemon_state.total_ideas_failed,
        total_cost_usd: daemon_state.total_cost_usd,
    })
}

async fn handle_list_ideas(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, StatusCode> {
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let ideas = db.list_all_ideas().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(ideas))
}

async fn handle_list_agents(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, StatusCode> {
    let reg = state.registry.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let agents = reg.list_all_agents().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(agents))
}

async fn handle_get_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let agent_id: evolver_core::types::AgentId =
        serde_json::from_str(&format!("\"{id}\"")).map_err(|_| StatusCode::BAD_REQUEST)?;
    let reg = state.registry.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let agent = reg.get_agent(&agent_id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    match agent {
        Some(a) => Ok(Json(a).into_response()),
        None => Err(StatusCode::NOT_FOUND),
    }
}

async fn handle_history(
    State(state): State<AppState>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<impl IntoResponse, StatusCode> {
    let format = params
        .get("format")
        .map(|s| s.as_str())
        .unwrap_or("md");

    let db = state
        .db
        .lock()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let report = crate::history::generate_basic_stats(&db, format);

    let content_type = match format {
        "html" => "text/html",
        _ => "text/markdown",
    };

    Ok((
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, content_type)],
        report,
    ))
}

async fn handle_list_failures(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, StatusCode> {
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let failures = db.list_failure_records().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(failures))
}

async fn handle_search_agents(
    State(state): State<AppState>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Result<impl IntoResponse, StatusCode> {
    let query = params.get("q").cloned().unwrap_or_default();
    if query.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let reg = state.registry.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let agents = reg.search_agents(&query).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(agents))
}

async fn handle_agent_lineage(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    let agent_id: evolver_core::types::AgentId =
        serde_json::from_str(&format!("\"{id}\"")).map_err(|_| StatusCode::BAD_REQUEST)?;
    let reg = state.registry.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let lineage = reg.get_lineage(&agent_id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(lineage))
}

// ---------------------------------------------------------------------------
// Command handlers
// ---------------------------------------------------------------------------

async fn handle_run(State(state): State<AppState>) -> Json<CommandResponse> {
    let _ = state.control_tx.send(ControlSignal::Run);
    Json(CommandResponse {
        ok: true,
        message: "Run signal sent".to_string(),
    })
}

async fn handle_stop(State(state): State<AppState>) -> Json<CommandResponse> {
    let _ = state.control_tx.send(ControlSignal::Stop);
    Json(CommandResponse {
        ok: true,
        message: "Stop signal sent".to_string(),
    })
}

async fn handle_pause(State(state): State<AppState>) -> Json<CommandResponse> {
    let _ = state.control_tx.send(ControlSignal::Pause);
    Json(CommandResponse {
        ok: true,
        message: "Pause signal sent".to_string(),
    })
}

async fn handle_resume(State(state): State<AppState>) -> Json<CommandResponse> {
    let _ = state.control_tx.send(ControlSignal::Resume);
    Json(CommandResponse {
        ok: true,
        message: "Resume signal sent".to_string(),
    })
}

// ---------------------------------------------------------------------------
// Idea curation handlers
// ---------------------------------------------------------------------------

async fn handle_set_priority(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PriorityRequest>,
) -> Result<Json<CommandResponse>, StatusCode> {
    let idea_id: evolver_core::types::IdeaId =
        serde_json::from_str(&format!("\"{id}\"")).map_err(|_| StatusCode::BAD_REQUEST)?;
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.update_idea_priority(&idea_id, body.priority)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CommandResponse {
        ok: true,
        message: format!("Priority set to {}", body.priority),
    }))
}

async fn handle_add_idea(
    State(state): State<AppState>,
    Json(body): Json<AddIdeaRequest>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    use evolver_core::types::*;
    let idea = Idea {
        id: IdeaId::new(),
        title: body.title,
        description: body.description,
        idea_type: IdeaType::Feature,
        complexity: Complexity::Medium,
        rationale: "User-submitted idea".to_string(),
        files_likely_affected: vec![],
        status: IdeaStatus::Queued,
        pool: Pool::Exploit,
        source_agent_id: AgentId::new(),
        generation: 0,
        scores: None,
        created_at: chrono::Utc::now(),
        user_priority: 1,
        source: "user".to_string(),
    };
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.insert_idea(&idea).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::to_value(&idea).unwrap()))
}

async fn handle_retry_idea(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CommandResponse>, StatusCode> {
    let idea_id: evolver_core::types::IdeaId =
        serde_json::from_str(&format!("\"{id}\"")).map_err(|_| StatusCode::BAD_REQUEST)?;
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.update_idea_status(&idea_id, evolver_core::types::IdeaStatus::Queued)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CommandResponse {
        ok: true,
        message: "Idea re-queued for retry".to_string(),
    }))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn branch_name_for_idea(idea_id: &evolver_core::types::IdeaId) -> String {
    let id_str = idea_id.to_string();
    format!("evolver/idea-{}", &id_str[..8.min(id_str.len())])
}

// ---------------------------------------------------------------------------
// Steering and merge control handlers
// ---------------------------------------------------------------------------

async fn handle_get_steering(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, StatusCode> {
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let axes = db.get_steering_axes().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(axes))
}

async fn handle_set_steering(
    State(state): State<AppState>,
    Json(body): Json<SetSteeringRequest>,
) -> Result<Json<CommandResponse>, StatusCode> {
    if body.weight > 10 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.set_steering_weight(&body.axis, body.weight)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CommandResponse {
        ok: true,
        message: format!("Set {} to {}", body.axis, body.weight),
    }))
}

async fn handle_get_merge_mode(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, StatusCode> {
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mode = db.get_merge_mode().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "mode": mode })))
}

async fn handle_set_merge_mode(
    State(state): State<AppState>,
    Json(body): Json<SetMergeModeRequest>,
) -> Result<Json<CommandResponse>, StatusCode> {
    let mode = match body.mode.as_str() {
        "manual" => evolver_core::types::MergeMode::Manual,
        _ => evolver_core::types::MergeMode::Auto,
    };
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.set_merge_mode(mode).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CommandResponse {
        ok: true,
        message: format!("Merge mode set to {}", body.mode),
    }))
}

async fn handle_approve_merge(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let idea_id: evolver_core::types::IdeaId = match serde_json::from_str(&format!("\"{id}\"")) {
        Ok(id) => id,
        Err(_) => return (StatusCode::BAD_REQUEST, Json(CommandResponse { ok: false, message: "Bad ID".to_string() })).into_response(),
    };

    // Atomically check-and-update: MergePending -> Merged.
    // This prevents two concurrent approves from both passing the check.
    let swapped = {
        let db = match state.db.lock() {
            Ok(d) => d,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        // First check if the idea exists at all (for 404 vs 409 distinction).
        match db.get_idea(&idea_id) {
            Ok(None) => return StatusCode::NOT_FOUND.into_response(),
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            Ok(Some(_)) => {}
        }
        match db.compare_and_swap_idea_status(
            &idea_id,
            evolver_core::types::IdeaStatus::MergePending,
            evolver_core::types::IdeaStatus::Merged,
        ) {
            Ok(swapped) => swapped,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    };

    if !swapped {
        return StatusCode::CONFLICT.into_response();
    }

    let branch_name = branch_name_for_idea(&idea_id);

    // Attempt the git merge
    if let Err(e) = state.git.merge_branch(&branch_name).await {
        // Merge failed — revert status back to MergePending using CAS.
        if let Ok(db) = state.db.lock() {
            let _ = db.compare_and_swap_idea_status(
                &idea_id,
                evolver_core::types::IdeaStatus::Merged,
                evolver_core::types::IdeaStatus::MergePending,
            );
        }
        return (StatusCode::CONFLICT, Json(CommandResponse {
            ok: false,
            message: format!("Merge failed: {e}"),
        })).into_response();
    }

    // Clean up branch (ignore errors)
    let _ = state.git.delete_branch(&branch_name).await;

    (StatusCode::OK, Json(CommandResponse {
        ok: true,
        message: "Merge approved".to_string(),
    })).into_response()
}

async fn handle_reject_merge(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let idea_id: evolver_core::types::IdeaId = match serde_json::from_str(&format!("\"{id}\"")) {
        Ok(id) => id,
        Err(_) => return (StatusCode::BAD_REQUEST, Json(CommandResponse { ok: false, message: "Bad ID".to_string() })).into_response(),
    };

    // Atomically check-and-update: MergePending -> Failed.
    // Also insert failure record while holding the lock. (I5: DB before branch delete)
    let swapped = {
        let db = match state.db.lock() {
            Ok(d) => d,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        // Check if the idea exists (for 404 vs 409 distinction).
        match db.get_idea(&idea_id) {
            Ok(None) => return StatusCode::NOT_FOUND.into_response(),
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            Ok(Some(_)) => {}
        }
        match db.compare_and_swap_idea_status(
            &idea_id,
            evolver_core::types::IdeaStatus::MergePending,
            evolver_core::types::IdeaStatus::Failed,
        ) {
            Ok(true) => {
                // Insert failure record while we have the lock
                let _ = db.insert_failure_record(&idea_id, "user_rejected", "Rejected by user in merge review");
                true
            }
            Ok(false) => false,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    };

    if !swapped {
        return StatusCode::CONFLICT.into_response();
    }

    // Clean up branch after DB is updated (I5: safe ordering)
    let branch_name = branch_name_for_idea(&idea_id);
    let _ = state.git.delete_branch(&branch_name).await;

    (StatusCode::OK, Json(CommandResponse {
        ok: true,
        message: "Merge rejected".to_string(),
    })).into_response()
}

// ---------------------------------------------------------------------------
// WebSocket
// ---------------------------------------------------------------------------

async fn handle_ws_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state))
}

async fn handle_ws(ws: WebSocket, state: AppState) {
    let mut rx = state.event_tx.subscribe();
    let (mut sender, mut receiver) = ws.split();

    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(event) => {
                        let json = serde_json::to_string(&event).unwrap_or_default();
                        if sender.send(Message::Text(json.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // Skip lagged events and continue
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        break;
                    }
                }
            }
            msg = receiver.next() => {
                match msg {
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {} // ignore client messages for now
                }
            }
        }
    }
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use evolver_core::config::EvolverConfig;
    use evolver_core::db::ProjectDb;
    use evolver_core::state::DaemonState;
    use evolver_registry::registry::Registry;
    use tower::ServiceExt; // for oneshot

    fn test_app_state() -> AppState {
        let db = Arc::new(Mutex::new(ProjectDb::open_in_memory().unwrap()));
        let registry = Arc::new(Mutex::new(Registry::open_in_memory().unwrap()));
        let config = Arc::new(EvolverConfig::default());
        let state = Arc::new(RwLock::new(DaemonState::default()));
        let (control_tx, _control_rx) = watch::channel(ControlSignal::Stop);
        let (event_tx, _event_rx) = broadcast::channel(128);
        let tmp = tempfile::TempDir::new().unwrap();
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@test.com", "commit", "--allow-empty", "-m", "init"])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        let git = Arc::new(crate::git::GitManager::new(tmp.path()).unwrap());
        // Keep the directory alive but allow OS cleanup on reboot
        let _ = tmp.keep();
        AppState {
            db,
            registry,
            config,
            state,
            control_tx,
            event_tx,
            project_name: "test-project".to_string(),
            project_path: "/tmp/test".to_string(),
            port: 3742,
            git,
        }
    }

    #[tokio::test]
    async fn test_get_info() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/info")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let info: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(info["project_name"], "test-project");
        assert_eq!(info["project_path"], "/tmp/test");
        assert_eq!(info["port"], 3742);
    }

    #[tokio::test]
    async fn test_get_status() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let status: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(status["phase"], "Idle");
        assert_eq!(status["generation"], 0);
        assert!(status["active_workers"].as_array().unwrap().is_empty());
        assert_eq!(status["is_paused"], false);
        assert!(status["started_at"].is_null());
    }

    #[tokio::test]
    async fn test_post_run() {
        let app_state = test_app_state();
        let mut control_rx = app_state.control_tx.subscribe();
        let app = router(app_state);
        let resp = app
            .oneshot(
                Request::post("/run")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let cmd: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cmd["ok"], true);

        // Verify the signal was sent
        control_rx.changed().await.unwrap();
        assert_eq!(*control_rx.borrow(), ControlSignal::Run);
    }

    #[tokio::test]
    async fn test_post_stop() {
        let app_state = test_app_state();
        let app = router(app_state);
        let resp = app
            .oneshot(
                Request::post("/stop")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let cmd: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cmd["ok"], true);
    }

    #[tokio::test]
    async fn test_post_pause() {
        let app_state = test_app_state();
        let mut control_rx = app_state.control_tx.subscribe();
        let app = router(app_state);
        let resp = app
            .oneshot(
                Request::post("/pause")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        control_rx.changed().await.unwrap();
        assert_eq!(*control_rx.borrow(), ControlSignal::Pause);
    }

    #[tokio::test]
    async fn test_post_resume() {
        let app_state = test_app_state();
        let mut control_rx = app_state.control_tx.subscribe();
        let app = router(app_state);
        let resp = app
            .oneshot(
                Request::post("/resume")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        control_rx.changed().await.unwrap();
        assert_eq!(*control_rx.borrow(), ControlSignal::Resume);
    }

    #[tokio::test]
    async fn test_get_ideas_empty() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/ideas")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let ideas: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(ideas.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_get_agents_empty() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/registry/agents")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let agents: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(agents.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_get_agent_not_found() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/registry/agents/00000000-0000-0000-0000-000000000000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn test_get_agent_bad_id() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/registry/agents/not-a-uuid")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_get_history_default_format() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/history")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("# Evolution History"));
        assert!(text.contains("Total ideas"));
    }

    #[tokio::test]
    async fn test_get_history_html_format() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/history?format=html")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("<h1>Evolution History</h1>"));
    }

    #[tokio::test]
    async fn test_get_failures_empty() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/failures")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let failures: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(failures.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_search_agents_empty_query() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/registry/search")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_search_agents_no_results() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/registry/search?q=nonexistent")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let agents: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(agents.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_search_agents_with_results() {
        let app_state = test_app_state();
        {
            let reg = app_state.registry.lock().unwrap();
            let agent = evolver_core::types::AgentDefinition {
                id: evolver_core::types::AgentId::new(),
                name: "Performance Optimizer".to_string(),
                generation: 0,
                parent_id: None,
                role: evolver_core::types::AgentRole::Ideation,
                system_prompt: "Focus on reducing latency and memory usage.".to_string(),
                tool_set: vec!["file_read".to_string()],
                model: "claude-opus-4-5-20250929".to_string(),
                temperature: 0.7,
                max_turns: 50,
                timeout_seconds: 1800,
                origin_project: None,
                origin_domain: vec![],
                origin_tech_stack: vec![],
                total_invocations: 0,
                success_rate: 0.0,
                avg_quality_score: 0.0,
                avg_cost_per_invocation: 0.0,
                ideas_merged_count: 0,
                status: evolver_core::types::AgentStatus::Active,
                created_at: chrono::Utc::now(),
                last_invoked_at: None,
            };
            reg.register_agent(&agent).unwrap();
        }
        let app = router(app_state);
        let resp = app
            .oneshot(
                Request::get("/registry/search?q=latency")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let agents: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(agents.as_array().unwrap().len(), 1);
        assert_eq!(agents[0]["name"], "Performance Optimizer");
    }

    #[tokio::test]
    async fn test_lineage_bad_id() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/registry/lineage/not-a-uuid")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_lineage_empty() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/registry/lineage/00000000-0000-0000-0000-000000000000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let lineage: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(lineage.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_lineage_with_parent() {
        let app_state = test_app_state();
        let parent_id;
        let child_id;
        {
            let reg = app_state.registry.lock().unwrap();
            let parent = evolver_core::types::AgentDefinition {
                id: evolver_core::types::AgentId::new(),
                name: "parent-agent".to_string(),
                generation: 0,
                parent_id: None,
                role: evolver_core::types::AgentRole::Ideation,
                system_prompt: "I am the parent.".to_string(),
                tool_set: vec!["file_read".to_string()],
                model: "claude-opus-4-5-20250929".to_string(),
                temperature: 0.7,
                max_turns: 50,
                timeout_seconds: 1800,
                origin_project: None,
                origin_domain: vec![],
                origin_tech_stack: vec![],
                total_invocations: 0,
                success_rate: 0.0,
                avg_quality_score: 0.0,
                avg_cost_per_invocation: 0.0,
                ideas_merged_count: 0,
                status: evolver_core::types::AgentStatus::Active,
                created_at: chrono::Utc::now(),
                last_invoked_at: None,
            };
            parent_id = parent.id;
            reg.register_agent(&parent).unwrap();

            let child = evolver_core::types::AgentDefinition {
                id: evolver_core::types::AgentId::new(),
                name: "child-agent".to_string(),
                generation: 1,
                parent_id: Some(parent_id),
                role: evolver_core::types::AgentRole::Ideation,
                system_prompt: "I am the child.".to_string(),
                tool_set: vec!["file_read".to_string()],
                model: "claude-opus-4-5-20250929".to_string(),
                temperature: 0.7,
                max_turns: 50,
                timeout_seconds: 1800,
                origin_project: None,
                origin_domain: vec![],
                origin_tech_stack: vec![],
                total_invocations: 0,
                success_rate: 0.0,
                avg_quality_score: 0.0,
                avg_cost_per_invocation: 0.0,
                ideas_merged_count: 0,
                status: evolver_core::types::AgentStatus::Active,
                created_at: chrono::Utc::now(),
                last_invoked_at: None,
            };
            child_id = child.id;
            reg.register_agent(&child).unwrap();
        }
        let app = router(app_state);
        let resp = app
            .oneshot(
                Request::get(&format!("/registry/lineage/{}", child_id.as_str()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let lineage: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let arr = lineage.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        // Ordered by generation DESC: child (gen 1) first, parent (gen 0) second
        assert_eq!(arr[0]["name"], "child-agent");
        assert_eq!(arr[1]["name"], "parent-agent");
    }

    // --- Idea curation tests ---

    fn make_test_idea() -> evolver_core::types::Idea {
        evolver_core::types::Idea {
            id: evolver_core::types::IdeaId::new(),
            title: "Test idea".to_string(),
            description: "A test".to_string(),
            idea_type: evolver_core::types::IdeaType::Feature,
            complexity: evolver_core::types::Complexity::Small,
            rationale: "Testing".to_string(),
            files_likely_affected: vec!["src/main.rs".into()],
            status: evolver_core::types::IdeaStatus::Queued,
            pool: evolver_core::types::Pool::Exploit,
            source_agent_id: evolver_core::types::AgentId::new(),
            generation: 1,
            scores: None,
            created_at: chrono::Utc::now(),
            user_priority: 0,
            source: "agent".to_string(),
        }
    }

    #[tokio::test]
    async fn test_post_set_priority() {
        let app_state = test_app_state();
        let idea_id = {
            let db = app_state.db.lock().unwrap();
            let idea = make_test_idea();
            db.insert_idea(&idea).unwrap();
            idea.id.as_str()
        };
        let app = router(app_state.clone());
        let resp = app
            .oneshot(
                Request::post(&format!("/ideas/{idea_id}/priority"))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"priority": 2}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let cmd: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cmd["ok"], true);
        assert!(cmd["message"].as_str().unwrap().contains("2"));

        // Verify the priority was persisted
        let db = app_state.db.lock().unwrap();
        let idea_id_parsed: evolver_core::types::IdeaId =
            serde_json::from_str(&format!("\"{idea_id}\"")).unwrap();
        let fetched = db.get_idea(&idea_id_parsed).unwrap().unwrap();
        assert_eq!(fetched.user_priority, 2);
    }

    #[tokio::test]
    async fn test_post_set_priority_bad_id() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::post("/ideas/not-a-uuid/priority")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"priority": 1}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_post_add_idea() {
        let app_state = test_app_state();
        let app = router(app_state.clone());
        let resp = app
            .oneshot(
                Request::post("/ideas")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"title":"My idea","description":"Do something"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let idea: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(idea["title"], "My idea");
        assert_eq!(idea["description"], "Do something");
        assert_eq!(idea["source"], "user");
        assert_eq!(idea["user_priority"], 1);
        assert_eq!(idea["status"], "Queued");
        assert_eq!(idea["pool"], "Exploit");

        // Verify persisted in DB
        let db = app_state.db.lock().unwrap();
        let all = db.list_all_ideas().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].title, "My idea");
        assert_eq!(all[0].source, "user");
    }

    #[tokio::test]
    async fn test_post_retry_idea() {
        let app_state = test_app_state();
        let idea_id = {
            let db = app_state.db.lock().unwrap();
            let mut idea = make_test_idea();
            idea.status = evolver_core::types::IdeaStatus::Failed;
            db.insert_idea(&idea).unwrap();
            idea.id.as_str()
        };
        let app = router(app_state.clone());
        let resp = app
            .oneshot(
                Request::post(&format!("/ideas/{idea_id}/retry"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let cmd: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cmd["ok"], true);

        // Verify status changed to Queued
        let db = app_state.db.lock().unwrap();
        let idea_id_parsed: evolver_core::types::IdeaId =
            serde_json::from_str(&format!("\"{idea_id}\"")).unwrap();
        let fetched = db.get_idea(&idea_id_parsed).unwrap().unwrap();
        assert_eq!(fetched.status, evolver_core::types::IdeaStatus::Queued);
    }

    #[tokio::test]
    async fn test_post_retry_idea_bad_id() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::post("/ideas/not-a-uuid/retry")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    // -----------------------------------------------------------------------
    // Steering and merge control tests
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn test_steering_get_empty() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/steering")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let axes: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
        assert!(axes.is_empty()); // no axes seeded yet, _merge_mode is excluded
    }

    #[tokio::test]
    async fn test_steering_set_and_get() {
        let app_state = test_app_state();

        // Set a steering axis
        let app = router(app_state.clone());
        let resp = app
            .oneshot(
                Request::put("/steering")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"axis":"security","weight":8}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let cmd: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cmd["ok"], true);
        assert!(cmd["message"].as_str().unwrap().contains("security"));

        // Get steering axes — should see the one we just set
        let app2 = router(app_state);
        let resp = app2
            .oneshot(
                Request::get("/steering")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let axes: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
        assert_eq!(axes.len(), 1);
        assert_eq!(axes[0]["axis"], "security");
        assert_eq!(axes[0]["weight"], 8);
    }

    #[tokio::test]
    async fn test_steering_weight_validation() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::put("/steering")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"axis":"security","weight":11}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_steering_weight_boundary() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::put("/steering")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"axis":"security","weight":10}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_merge_mode_default_auto() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::get("/merge-mode")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let mode: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(mode["mode"], "Auto");
    }

    #[tokio::test]
    async fn test_merge_mode_set_manual() {
        let app_state = test_app_state();

        // Set to manual
        let app = router(app_state.clone());
        let resp = app
            .oneshot(
                Request::put("/merge-mode")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"mode":"manual"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        // Verify it changed
        let app2 = router(app_state);
        let resp = app2
            .oneshot(
                Request::get("/merge-mode")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let mode: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(mode["mode"], "Manual");
    }

    #[tokio::test]
    async fn test_approve_merge() {
        let app_state = test_app_state();
        let idea_id = {
            let db = app_state.db.lock().unwrap();
            let idea = evolver_core::types::Idea {
                id: evolver_core::types::IdeaId::new(),
                title: "Test merge idea".to_string(),
                description: "To be approved".to_string(),
                idea_type: evolver_core::types::IdeaType::Feature,
                complexity: evolver_core::types::Complexity::Small,
                rationale: "Testing".to_string(),
                files_likely_affected: vec![],
                status: evolver_core::types::IdeaStatus::MergePending,
                pool: evolver_core::types::Pool::Exploit,
                source_agent_id: evolver_core::types::AgentId::new(),
                generation: 1,
                scores: None,
                created_at: chrono::Utc::now(),
                user_priority: 0,
                source: "agent".to_string(),
            };
            let id = idea.id.as_str();
            db.insert_idea(&idea).unwrap();
            id
        };

        let app = router(app_state.clone());
        let resp = app
            .oneshot(
                Request::post(&format!("/merge-queue/{idea_id}/approve"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // The branch doesn't exist in the test repo, so git merge will fail -> 409 CONFLICT
        assert_eq!(resp.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn test_reject_merge() {
        let app_state = test_app_state();
        let idea_id = {
            let db = app_state.db.lock().unwrap();
            let idea = evolver_core::types::Idea {
                id: evolver_core::types::IdeaId::new(),
                title: "Test reject idea".to_string(),
                description: "To be rejected".to_string(),
                idea_type: evolver_core::types::IdeaType::Feature,
                complexity: evolver_core::types::Complexity::Small,
                rationale: "Testing".to_string(),
                files_likely_affected: vec![],
                status: evolver_core::types::IdeaStatus::MergePending,
                pool: evolver_core::types::Pool::Exploit,
                source_agent_id: evolver_core::types::AgentId::new(),
                generation: 1,
                scores: None,
                created_at: chrono::Utc::now(),
                user_priority: 0,
                source: "agent".to_string(),
            };
            let id = idea.id.as_str();
            db.insert_idea(&idea).unwrap();
            id
        };

        let app = router(app_state.clone());
        let resp = app
            .oneshot(
                Request::post(&format!("/merge-queue/{idea_id}/reject"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let cmd: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cmd["ok"], true);
        assert_eq!(cmd["message"], "Merge rejected");

        // Verify status changed to Failed
        let db = app_state.db.lock().unwrap();
        let idea_id_typed: evolver_core::types::IdeaId =
            serde_json::from_str(&format!("\"{idea_id}\"")).unwrap();
        let idea = db.get_idea(&idea_id_typed).unwrap().unwrap();
        assert_eq!(idea.status, evolver_core::types::IdeaStatus::Failed);

        // Verify failure record was created
        let failures = db.list_failure_records().unwrap();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].reason, "user_rejected");
    }

    #[tokio::test]
    async fn test_approve_merge_bad_id() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::post("/merge-queue/not-a-uuid/approve")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_reject_merge_bad_id() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::post("/merge-queue/not-a-uuid/reject")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_approve_merge_wrong_state() {
        let app_state = test_app_state();
        let idea_id = {
            let db = app_state.db.lock().unwrap();
            let idea = evolver_core::types::Idea {
                id: evolver_core::types::IdeaId::new(),
                title: "Wrong state idea".to_string(),
                description: "In queued state".to_string(),
                idea_type: evolver_core::types::IdeaType::Feature,
                complexity: evolver_core::types::Complexity::Small,
                rationale: "Testing".to_string(),
                files_likely_affected: vec![],
                status: evolver_core::types::IdeaStatus::Queued,
                pool: evolver_core::types::Pool::Exploit,
                source_agent_id: evolver_core::types::AgentId::new(),
                generation: 1,
                scores: None,
                created_at: chrono::Utc::now(),
                user_priority: 0,
                source: "agent".to_string(),
            };
            let id = idea.id.as_str();
            db.insert_idea(&idea).unwrap();
            id
        };

        let app = router(app_state);
        let resp = app
            .oneshot(
                Request::post(&format!("/merge-queue/{idea_id}/approve"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn test_reject_merge_wrong_state() {
        let app_state = test_app_state();
        let idea_id = {
            let db = app_state.db.lock().unwrap();
            let idea = evolver_core::types::Idea {
                id: evolver_core::types::IdeaId::new(),
                title: "Wrong state idea".to_string(),
                description: "In queued state".to_string(),
                idea_type: evolver_core::types::IdeaType::Feature,
                complexity: evolver_core::types::Complexity::Small,
                rationale: "Testing".to_string(),
                files_likely_affected: vec![],
                status: evolver_core::types::IdeaStatus::Queued,
                pool: evolver_core::types::Pool::Exploit,
                source_agent_id: evolver_core::types::AgentId::new(),
                generation: 1,
                scores: None,
                created_at: chrono::Utc::now(),
                user_priority: 0,
                source: "agent".to_string(),
            };
            let id = idea.id.as_str();
            db.insert_idea(&idea).unwrap();
            id
        };

        let app = router(app_state);
        let resp = app
            .oneshot(
                Request::post(&format!("/merge-queue/{idea_id}/reject"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn test_approve_merge_not_found() {
        let app = router(test_app_state());
        let resp = app
            .oneshot(
                Request::post("/merge-queue/00000000-0000-0000-0000-000000000000/approve")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }
}
