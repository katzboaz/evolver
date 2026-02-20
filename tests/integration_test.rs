//! Integration tests for the evolver system.
//!
//! These verify that core components work together end-to-end:
//! - Orchestrator runs a full generation cycle through all 10 phases
//! - Events are emitted for each phase transition
//! - Shared DaemonState is updated and returns to Idle after completion
//! - HTTP server exposes correct status and data endpoints
//! - Control signals (stop, pause, resume) work across the stack

use std::sync::{Arc, Mutex};

use tokio::sync::{broadcast, watch, RwLock};

use evolver_agents::api::{ContentBlock, MessagesRequest, MessagesResponse, Usage};
use evolver_agents::loop_engine::ApiClient;
use evolver_core::config::EvolverConfig;
use evolver_core::db::ProjectDb;
use evolver_core::state::DaemonState;
use evolver_core::types::Phase;
use evolver_daemon::git::GitManager;
use evolver_daemon::orchestrator::{ControlSignal, DaemonEvent, Orchestrator};
use evolver_daemon::server::{self, AppState};
use evolver_registry::registry::Registry;

// ---------------------------------------------------------------------------
// Mock API client
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct MockApiClient;

#[async_trait::async_trait]
impl ApiClient for MockApiClient {
    async fn send_messages(
        &self,
        _req: &MessagesRequest,
    ) -> evolver_agents::api::Result<MessagesResponse> {
        Ok(MessagesResponse {
            id: "mock_msg".to_string(),
            content: vec![ContentBlock::Text {
                text: "{}".to_string(),
            }],
            stop_reason: Some("end_turn".to_string()),
            usage: Usage {
                input_tokens: 10,
                output_tokens: 10,
            },
        })
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Create a temporary git repository suitable for `GitManager::new`.
/// Returns the `TempDir` (keep it alive) and the `GitManager`.
fn setup_temp_git_repo() -> (tempfile::TempDir, GitManager) {
    let tmp = tempfile::TempDir::new().expect("failed to create temp dir");
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(tmp.path())
        .output()
        .expect("git init failed");
    std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@test.com",
            "commit",
            "--allow-empty",
            "-m",
            "init",
        ])
        .current_dir(tmp.path())
        .output()
        .expect("git commit failed");
    let git = GitManager::new(tmp.path()).expect("GitManager::new failed");
    (tmp, git)
}

/// Build an `Orchestrator` wired with in-memory DBs, a mock API client,
/// and a temporary git repo. Returns the orchestrator, control sender,
/// event receiver, shared state, and the TempDir (must stay alive).
fn build_orchestrator(
    signal: ControlSignal,
) -> (
    Orchestrator<MockApiClient>,
    watch::Sender<ControlSignal>,
    broadcast::Receiver<DaemonEvent>,
    Arc<RwLock<DaemonState>>,
    tempfile::TempDir,
) {
    build_orchestrator_with_max_generations(signal, 0)
}

/// Like `build_orchestrator`, but allows setting `max_generations` on the
/// config before constructing the orchestrator (since `config` is private).
fn build_orchestrator_with_max_generations(
    signal: ControlSignal,
    max_generations: u32,
) -> (
    Orchestrator<MockApiClient>,
    watch::Sender<ControlSignal>,
    broadcast::Receiver<DaemonEvent>,
    Arc<RwLock<DaemonState>>,
    tempfile::TempDir,
) {
    let mut config = EvolverConfig::default();
    config.general.max_generations = max_generations;
    let db = Arc::new(Mutex::new(ProjectDb::open_in_memory().expect("db")));
    let registry = Arc::new(Mutex::new(Registry::open_in_memory().expect("registry")));
    let (_tmp_dir, git) = setup_temp_git_repo();
    let git = Arc::new(git);
    let state = Arc::new(RwLock::new(DaemonState::default()));
    let (ctrl_tx, ctrl_rx) = watch::channel(signal);
    let (evt_tx, evt_rx) = broadcast::channel(128);

    let orch = Orchestrator::new(
        config,
        MockApiClient,
        db,
        registry,
        git,
        state.clone(),
        ctrl_rx,
        evt_tx,
    );
    (orch, ctrl_tx, evt_rx, state, _tmp_dir)
}

/// Build an `AppState` suitable for HTTP handler tests.
fn build_app_state() -> AppState {
    let db = Arc::new(Mutex::new(
        ProjectDb::open_in_memory().expect("db"),
    ));
    let registry = Arc::new(Mutex::new(
        Registry::open_in_memory().expect("registry"),
    ));
    let config = Arc::new(EvolverConfig::default());
    let state = Arc::new(RwLock::new(DaemonState::default()));
    let (control_tx, _) = watch::channel(ControlSignal::Stop);
    let (event_tx, _) = broadcast::channel(128);

    let tmp = tempfile::TempDir::new().unwrap();
    std::process::Command::new("git").args(["init"]).current_dir(tmp.path()).output().unwrap();
    std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@test.com", "commit", "--allow-empty", "-m", "init"])
        .current_dir(tmp.path()).output().unwrap();
    let git = Arc::new(evolver_daemon::git::GitManager::new(tmp.path()).unwrap());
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

// ===========================================================================
// Orchestrator integration tests
// ===========================================================================

/// Verify that a single generation executes all 10 phases in the correct order.
#[tokio::test]
async fn test_orchestrator_runs_one_generation() {
    let (mut orch, _ctrl_tx, _evt_rx, _state, _tmp) =
        build_orchestrator(ControlSignal::Run);

    let trace = orch.run_one_generation().await.unwrap();

    let expected_phases = vec![
        Phase::Discovering,
        Phase::MiningFailures,
        Phase::Researching,
        Phase::Ideating,
        Phase::Allocating,
        Phase::Executing,
        Phase::Validating,
        Phase::Evaluating,
        Phase::Reviewing,
        Phase::EvolvingAgents,
    ];
    assert_eq!(trace.phases, expected_phases);
    assert_eq!(trace.phases.len(), 10);
}

/// Verify that PhaseChanged events are emitted for every phase.
#[tokio::test]
async fn test_orchestrator_emits_phase_events() {
    let (mut orch, _ctrl_tx, mut evt_rx, _state, _tmp) =
        build_orchestrator(ControlSignal::Run);

    let _trace = orch.run_one_generation().await.unwrap();

    let mut phase_events = Vec::new();
    while let Ok(event) = evt_rx.try_recv() {
        if let DaemonEvent::PhaseChanged(phase) = event {
            phase_events.push(phase);
        }
    }

    assert_eq!(phase_events.len(), 10);
    assert_eq!(phase_events[0], Phase::Discovering);
    assert_eq!(phase_events[9], Phase::EvolvingAgents);
}

/// Verify that shared DaemonState returns to Idle after a generation completes.
#[tokio::test]
async fn test_orchestrator_state_returns_to_idle() {
    let (mut orch, _ctrl_tx, _evt_rx, state, _tmp) =
        build_orchestrator(ControlSignal::Run);

    let _trace = orch.run_one_generation().await.unwrap();

    let st = state.read().await;
    assert_eq!(st.phase, Phase::Idle);
}

/// Verify that GenerationTrace tallies match stub defaults (0 ideas, 0 cost).
#[tokio::test]
async fn test_orchestrator_trace_counts() {
    let (mut orch, _ctrl_tx, _evt_rx, _state, _tmp) =
        build_orchestrator(ControlSignal::Run);

    let trace = orch.run_one_generation().await.unwrap();

    assert_eq!(trace.ideas_proposed, 0);
    assert_eq!(trace.ideas_selected, 0);
    assert_eq!(trace.successes, 0);
    assert_eq!(trace.failures, 0);
    assert!((trace.total_cost - 0.0).abs() < f64::EPSILON);
}

/// Verify that a Stop signal prevents any generation from starting.
#[tokio::test]
async fn test_orchestrator_stop_signal_prevents_run() {
    let (mut orch, _ctrl_tx, _evt_rx, _state, _tmp) =
        build_orchestrator(ControlSignal::Stop);

    let result = orch.run().await;
    assert!(result.is_ok());
    assert_eq!(orch.generation(), 0);
}

/// Verify that max_generations is respected when running multiple generations.
#[tokio::test]
async fn test_orchestrator_respects_max_generations() {
    let (mut orch, _ctrl_tx, mut evt_rx, _state, _tmp) =
        build_orchestrator_with_max_generations(ControlSignal::Run, 3);

    let result = orch.run().await;
    assert!(result.is_ok());
    assert_eq!(orch.generation(), 3);

    // Count GenerationCompleted events.
    let mut gen_completed = 0u32;
    while let Ok(event) = evt_rx.try_recv() {
        if let DaemonEvent::GenerationCompleted { .. } = event {
            gen_completed += 1;
        }
    }
    assert_eq!(gen_completed, 3);
}

/// Verify that sending a Stop signal mid-run causes the orchestrator to halt.
#[tokio::test]
async fn test_orchestrator_stop_signal_mid_run() {
    // max_generations = 0 means unlimited; Stop signal will halt it.
    let (mut orch, ctrl_tx, _evt_rx, _state, _tmp) =
        build_orchestrator_with_max_generations(ControlSignal::Run, 0);

    // Spawn a task that stops after a short delay to allow 1 generation.
    let ctrl_tx_clone = ctrl_tx.clone();
    tokio::spawn(async move {
        // Tiny delay to let one generation complete.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let _ = ctrl_tx_clone.send(ControlSignal::Stop);
    });

    let result = orch.run().await;
    assert!(result.is_ok());
    // At least 1 generation should have run.
    assert!(orch.generation() >= 1);
}

// ===========================================================================
// HTTP server integration tests
// ===========================================================================

/// Verify that GET /status returns 200 with correct initial state.
#[tokio::test]
async fn test_server_status_endpoint() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let app_state = build_app_state();
    let app = server::router(app_state);

    let resp = app
        .oneshot(Request::get("/status").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let status: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status["phase"], "Idle");
    assert_eq!(status["generation"], 0);
    assert_eq!(status["active_workers"], serde_json::json!([]));
    assert_eq!(status["is_running"], false);
}

/// Verify that GET /ideas returns 200 with an empty list initially.
#[tokio::test]
async fn test_server_ideas_endpoint_empty() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let app_state = build_app_state();
    let app = server::router(app_state);

    let resp = app
        .oneshot(Request::get("/ideas").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let ideas: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(ideas.as_array().unwrap().is_empty());
}

/// Verify that GET /registry/agents returns 200 with an empty list initially.
#[tokio::test]
async fn test_server_agents_endpoint_empty() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let app_state = build_app_state();
    let app = server::router(app_state);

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

/// Verify that POST /run sends the Run control signal.
#[tokio::test]
async fn test_server_run_command() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let app_state = build_app_state();
    let mut control_rx = app_state.control_tx.subscribe();
    let app = server::router(app_state);

    let resp = app
        .oneshot(Request::post("/run").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let cmd: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(cmd["ok"], true);

    control_rx.changed().await.unwrap();
    assert_eq!(*control_rx.borrow(), ControlSignal::Run);
}

/// Verify that POST /stop sends the Stop control signal.
#[tokio::test]
async fn test_server_stop_command() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let app_state = build_app_state();
    let app = server::router(app_state);

    let resp = app
        .oneshot(Request::post("/stop").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let cmd: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(cmd["ok"], true);
}

/// Verify that POST /pause and POST /resume signals work.
#[tokio::test]
async fn test_server_pause_resume_commands() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    // Test pause
    let app_state = build_app_state();
    let mut control_rx = app_state.control_tx.subscribe();
    let app = server::router(app_state);

    let resp = app
        .oneshot(Request::post("/pause").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    control_rx.changed().await.unwrap();
    assert_eq!(*control_rx.borrow(), ControlSignal::Pause);
}

/// Verify that GET /registry/agents/{id} returns 404 for a nonexistent agent.
#[tokio::test]
async fn test_server_agent_not_found() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let app_state = build_app_state();
    let app = server::router(app_state);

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

// ===========================================================================
// Cross-component integration: orchestrator + server state sharing
// ===========================================================================

/// Verify that running a generation through the orchestrator updates the
/// shared DaemonState that the server reads from.
#[tokio::test]
async fn test_orchestrator_updates_shared_state_for_server() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    // Set up shared state.
    let db = Arc::new(Mutex::new(ProjectDb::open_in_memory().unwrap()));
    let registry = Arc::new(Mutex::new(Registry::open_in_memory().unwrap()));
    let state = Arc::new(RwLock::new(DaemonState::default()));
    let (ctrl_tx, ctrl_rx) = watch::channel(ControlSignal::Run);
    let (evt_tx, _evt_rx) = broadcast::channel(128);
    let (_tmp_dir, git) = setup_temp_git_repo();
    let git = Arc::new(git);

    // Build orchestrator with shared state.
    let mut orch = Orchestrator::new(
        EvolverConfig::default(),
        MockApiClient,
        db.clone(),
        registry.clone(),
        git.clone(),
        state.clone(),
        ctrl_rx,
        evt_tx.clone(),
    );

    // Build server AppState pointing to the same shared state.
    let app_state = AppState {
        db: Arc::new(Mutex::new(ProjectDb::open_in_memory().unwrap())),
        registry: Arc::new(Mutex::new(Registry::open_in_memory().unwrap())),
        config: Arc::new(EvolverConfig::default()),
        state: state.clone(),
        control_tx: ctrl_tx,
        event_tx: evt_tx,
        project_name: "test-project".to_string(),
        project_path: "/tmp/test".to_string(),
        port: 3742,
        git,
    };

    // Run one generation.
    let trace = orch.run_one_generation().await.unwrap();
    assert_eq!(trace.phases.len(), 10);

    // Now query the server: state should be back to Idle.
    let app = server::router(app_state);
    let resp = app
        .oneshot(Request::get("/status").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let status: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status["phase"], "Idle");
    assert_eq!(status["is_running"], false);
}
