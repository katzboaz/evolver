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
use serde::Serialize;
use tokio::sync::{RwLock, broadcast, watch};
use tower_http::cors::CorsLayer;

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
        // Queries
        .route("/status", get(handle_status))
        .route("/ideas", get(handle_list_ideas))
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
        .layer(CorsLayer::permissive())
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Query handlers
// ---------------------------------------------------------------------------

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
        AppState {
            db,
            registry,
            config,
            state,
            control_tx,
            event_tx,
        }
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
}
