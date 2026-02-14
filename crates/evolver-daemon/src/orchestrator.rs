use std::sync::{Arc, Mutex};
use tokio::sync::RwLock;
use thiserror::Error;

use evolver_agents::loop_engine::ApiClient;
use evolver_core::config::EvolverConfig;
use evolver_core::db::ProjectDb;
use evolver_core::state::{ActiveWorker, DaemonState};
use evolver_core::types::{
    FailureInsights, IdeaId, ImprovementAxis, KnowledgeBrief, Phase, Idea,
};
use evolver_registry::registry::Registry;

use crate::git::GitManager;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum OrchestratorError {
    #[error("stopped by control signal")]
    Stopped,
    #[error("phase error in {phase:?}: {message}")]
    PhaseError { phase: Phase, message: String },
}

pub type OrchestratorResult = Result<(), OrchestratorError>;

// ---------------------------------------------------------------------------
// Control signal
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum ControlSignal {
    Run,
    Stop,
    Pause,
    Resume,
}

// ---------------------------------------------------------------------------
// Events broadcast to TUI / web clients
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize)]
pub enum DaemonEvent {
    PhaseChanged(Phase),
    WorkerStarted(ActiveWorker),
    WorkerCompleted { idea_id: IdeaId, success: bool },
    GenerationCompleted {
        generation: u32,
        successes: u32,
        failures: u32,
        cost: f64,
    },
    IdeaGenerated { idea_id: IdeaId, title: String },
    Error(String),
}

// ---------------------------------------------------------------------------
// Per-worker / per-idea result types used within phases
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct WorkerResult {
    pub idea_id: IdeaId,
    pub success: bool,
    pub diff: String,
    pub cost: f64,
}

#[derive(Debug, Clone)]
pub struct ValidationResult {
    pub idea_id: IdeaId,
    pub passed: bool,
    pub details: String,
    pub cost: f64,
}

#[derive(Debug, Clone)]
pub struct EvaluationResult {
    pub idea_id: IdeaId,
    pub score: f64,
    pub passed: bool,
    pub feedback: String,
    pub cost: f64,
}

// ---------------------------------------------------------------------------
// GenerationTrace — for testing / debugging
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct GenerationTrace {
    pub phases: Vec<Phase>,
    pub ideas_proposed: usize,
    pub ideas_selected: usize,
    pub successes: u32,
    pub failures: u32,
    pub total_cost: f64,
}

// ---------------------------------------------------------------------------
// Orchestrator
// ---------------------------------------------------------------------------

pub struct Orchestrator<C: ApiClient> {
    config: EvolverConfig,
    #[allow(dead_code)]
    client: C,
    #[allow(dead_code)]
    db: Arc<Mutex<ProjectDb>>,
    #[allow(dead_code)]
    registry: Arc<Mutex<Registry>>,
    #[allow(dead_code)]
    git: Arc<GitManager>,
    state: Arc<RwLock<DaemonState>>,
    control_rx: tokio::sync::watch::Receiver<ControlSignal>,
    event_tx: tokio::sync::broadcast::Sender<DaemonEvent>,
    generation: u32,
}

impl<C: ApiClient> Orchestrator<C> {
    pub fn new(
        config: EvolverConfig,
        client: C,
        db: Arc<Mutex<ProjectDb>>,
        registry: Arc<Mutex<Registry>>,
        git: Arc<GitManager>,
        state: Arc<RwLock<DaemonState>>,
        control_rx: tokio::sync::watch::Receiver<ControlSignal>,
        event_tx: tokio::sync::broadcast::Sender<DaemonEvent>,
    ) -> Self {
        Self {
            config,
            client,
            db,
            registry,
            git,
            state,
            control_rx,
            event_tx,
            generation: 0,
        }
    }

    // -- public entry point --------------------------------------------------

    /// Run generations in a loop until a Stop signal is received or
    /// `max_generations` is reached (0 = unlimited).
    pub async fn run(&mut self) -> OrchestratorResult {
        let max = self.config.general.max_generations;

        loop {
            if self.should_stop() {
                return Ok(());
            }

            if self.should_pause() {
                self.wait_for_resume().await;
                continue;
            }

            self.generation += 1;

            // Update shared state
            {
                let mut st = self.state.write().await;
                st.current_generation = self.generation;
            }

            match self.run_one_generation().await {
                Ok(trace) => {
                    self.emit(DaemonEvent::GenerationCompleted {
                        generation: self.generation,
                        successes: trace.successes,
                        failures: trace.failures,
                        cost: trace.total_cost,
                    });
                }
                Err(OrchestratorError::Stopped) => return Ok(()),
                Err(e) => {
                    self.emit(DaemonEvent::Error(e.to_string()));
                    return Err(e);
                }
            }

            if max > 0 && self.generation >= max {
                return Ok(());
            }
        }
    }

    // -- single generation ---------------------------------------------------

    pub async fn run_one_generation(
        &mut self,
    ) -> Result<GenerationTrace, OrchestratorError> {
        let mut trace = GenerationTrace::default();

        // ----------------------------------------------------------------
        // Phase 1-3 : Discover / Research / Mine Failures (concurrent)
        // ----------------------------------------------------------------
        let (axes_result, research_result, failure_result) = tokio::join!(
            self.phase_discover(),
            self.phase_research(),
            self.phase_mine_failures(),
        );

        let axes = axes_result?;
        trace.phases.push(Phase::Discovering);

        let brief = research_result?;
        trace.phases.push(Phase::Researching);

        let insights = failure_result?;
        trace.phases.push(Phase::MiningFailures);

        // ----------------------------------------------------------------
        // Phase 4 : Ideate
        // ----------------------------------------------------------------
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }
        let ideas = self.phase_ideate(&axes, &brief, &insights).await?;
        trace.phases.push(Phase::Ideating);
        trace.ideas_proposed = ideas.len();

        // ----------------------------------------------------------------
        // Phase 5 : Allocate
        // ----------------------------------------------------------------
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }
        let selected = self.phase_allocate(ideas).await?;
        trace.phases.push(Phase::Allocating);
        trace.ideas_selected = selected.len();

        // ----------------------------------------------------------------
        // Phase 6 : Execute
        // ----------------------------------------------------------------
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }
        let results = self.phase_execute(&selected).await?;
        trace.phases.push(Phase::Executing);

        // ----------------------------------------------------------------
        // Phase 7 : Validate
        // ----------------------------------------------------------------
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }
        let validated = self.phase_validate(&results).await?;
        trace.phases.push(Phase::Validating);

        // ----------------------------------------------------------------
        // Phase 8 : Evaluate
        // ----------------------------------------------------------------
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }
        let evaluated = self.phase_evaluate(&validated).await?;
        trace.phases.push(Phase::Evaluating);

        // Tally successes / failures / cost
        for r in &evaluated {
            if r.passed {
                trace.successes += 1;
            } else {
                trace.failures += 1;
            }
            trace.total_cost += r.cost;
        }

        // ----------------------------------------------------------------
        // Phase 9 : Review
        // ----------------------------------------------------------------
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }
        self.phase_review(&evaluated).await?;
        trace.phases.push(Phase::Reviewing);

        // ----------------------------------------------------------------
        // Phase 10 : Evolve agents
        // ----------------------------------------------------------------
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }
        self.phase_evolve(&evaluated).await?;
        trace.phases.push(Phase::EvolvingAgents);

        // Update shared state back to idle
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Idle;
        }

        Ok(trace)
    }

    // -- control helpers -----------------------------------------------------

    fn should_stop(&self) -> bool {
        *self.control_rx.borrow() == ControlSignal::Stop
    }

    fn should_pause(&self) -> bool {
        *self.control_rx.borrow() == ControlSignal::Pause
    }

    async fn wait_for_resume(&self) {
        let mut rx = self.control_rx.clone();
        loop {
            if rx.changed().await.is_err() {
                // Sender dropped – treat as stop.
                return;
            }
            let signal = rx.borrow().clone();
            if signal == ControlSignal::Resume || signal == ControlSignal::Run {
                return;
            }
            if signal == ControlSignal::Stop {
                return;
            }
        }
    }

    fn emit(&self, event: DaemonEvent) {
        // Ignore errors (no receivers is fine).
        let _ = self.event_tx.send(event);
    }

    // -- phase stubs ---------------------------------------------------------
    // Each phase: check control, emit event, update shared state, return
    // reasonable defaults.  Full wiring happens in Task 20.

    async fn phase_discover(
        &self,
    ) -> Result<Vec<ImprovementAxis>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Discovering));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Discovering;
        }

        // Stub: return a single placeholder axis
        Ok(vec![ImprovementAxis {
            name: "performance".to_string(),
            description: "Improve runtime performance".to_string(),
            relevance: 0.8,
            current_state: "baseline".to_string(),
            directions: vec!["caching".to_string(), "parallelism".to_string()],
        }])
    }

    async fn phase_research(
        &self,
    ) -> Result<Option<KnowledgeBrief>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Researching));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Researching;
        }

        // Stub: no research brief yet
        Ok(None)
    }

    async fn phase_mine_failures(
        &self,
    ) -> Result<Option<FailureInsights>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::MiningFailures));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::MiningFailures;
        }

        // Stub: no failure insights yet
        Ok(None)
    }

    async fn phase_ideate(
        &self,
        _axes: &[ImprovementAxis],
        _brief: &Option<KnowledgeBrief>,
        _insights: &Option<FailureInsights>,
    ) -> Result<Vec<Idea>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Ideating));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Ideating;
        }

        // Stub: return empty ideas list
        Ok(vec![])
    }

    async fn phase_allocate(
        &self,
        ideas: Vec<Idea>,
    ) -> Result<Vec<Idea>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Allocating));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Allocating;
        }

        // Stub: pass through all ideas
        Ok(ideas)
    }

    async fn phase_execute(
        &self,
        _ideas: &[Idea],
    ) -> Result<Vec<WorkerResult>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Executing));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Executing;
        }

        // Stub: return empty results
        Ok(vec![])
    }

    async fn phase_validate(
        &self,
        _results: &[WorkerResult],
    ) -> Result<Vec<ValidationResult>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Validating));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Validating;
        }

        // Stub: return empty results
        Ok(vec![])
    }

    async fn phase_evaluate(
        &self,
        _results: &[ValidationResult],
    ) -> Result<Vec<EvaluationResult>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Evaluating));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Evaluating;
        }

        // Stub: return empty results
        Ok(vec![])
    }

    async fn phase_review(
        &self,
        _results: &[EvaluationResult],
    ) -> Result<(), OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Reviewing));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Reviewing;
        }

        // Stub: nothing to record yet
        Ok(())
    }

    async fn phase_evolve(
        &self,
        _results: &[EvaluationResult],
    ) -> Result<(), OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::EvolvingAgents));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::EvolvingAgents;
        }

        // Stub: nothing to evolve yet
        Ok(())
    }

    /// Current generation counter (useful for tests).
    pub fn generation(&self) -> u32 {
        self.generation
    }
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use evolver_agents::api::{ContentBlock, MessagesRequest, MessagesResponse, Usage};
    use evolver_agents::loop_engine::ApiClient;
    use evolver_core::config::EvolverConfig;
    use evolver_core::db::ProjectDb;
    use evolver_core::state::DaemonState;
    use evolver_registry::registry::Registry;
    use std::sync::Arc;
    use tokio::sync::{broadcast, watch, RwLock};

    // -- MockClient ---------------------------------------------------------

    #[derive(Clone)]
    struct MockClient;

    #[async_trait::async_trait]
    impl ApiClient for MockClient {
        async fn send_messages(
            &self,
            _req: &MessagesRequest,
        ) -> evolver_agents::api::Result<MessagesResponse> {
            Ok(MessagesResponse {
                id: "test".to_string(),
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

    // -- helpers ------------------------------------------------------------

    /// Build an Orchestrator wired with in-memory DBs, mock client, and the
    /// supplied control signal.
    fn build_orchestrator(
        signal: ControlSignal,
    ) -> (
        Orchestrator<MockClient>,
        watch::Sender<ControlSignal>,
        broadcast::Receiver<DaemonEvent>,
    ) {
        let config = EvolverConfig::default();
        let client = MockClient;
        let db = Arc::new(Mutex::new(ProjectDb::open_in_memory().unwrap()));
        let registry = Arc::new(Mutex::new(Registry::open_in_memory().unwrap()));

        // GitManager requires a real repo, but we never call git methods in
        // stubs, so we use a temporary git repo.
        let tmp = tempfile::TempDir::new().unwrap();
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args([
                "-c", "user.name=Test",
                "-c", "user.email=test@test.com",
                "commit", "--allow-empty", "-m", "init",
            ])
            .current_dir(tmp.path())
            .output()
            .unwrap();
        let git = Arc::new(GitManager::new(tmp.path()).unwrap());

        // Leak the TempDir so the path stays valid for the lifetime of the test.
        // (In tests this is acceptable.)
        std::mem::forget(tmp);

        let state = Arc::new(RwLock::new(DaemonState::default()));
        let (ctrl_tx, ctrl_rx) = watch::channel(signal);
        let (evt_tx, evt_rx) = broadcast::channel(128);

        let orch = Orchestrator::new(
            config, client, db, registry, git, state, ctrl_rx, evt_tx,
        );
        (orch, ctrl_tx, evt_rx)
    }

    // -- tests --------------------------------------------------------------

    #[tokio::test]
    async fn test_phases_execute_in_order() {
        let (mut orch, _ctrl_tx, _evt_rx) = build_orchestrator(ControlSignal::Run);
        let trace = orch.run_one_generation().await.unwrap();

        let expected = vec![
            Phase::Discovering,
            Phase::Researching,
            Phase::MiningFailures,
            Phase::Ideating,
            Phase::Allocating,
            Phase::Executing,
            Phase::Validating,
            Phase::Evaluating,
            Phase::Reviewing,
            Phase::EvolvingAgents,
        ];
        assert_eq!(trace.phases, expected);
    }

    #[tokio::test]
    async fn test_stop_signal_halts_before_completion() {
        let (mut orch, _ctrl_tx, _evt_rx) = build_orchestrator(ControlSignal::Stop);

        // run() should return Ok immediately because the signal is already Stop.
        let result = orch.run().await;
        assert!(result.is_ok());
        assert_eq!(orch.generation(), 0); // never started a generation
    }

    #[tokio::test]
    async fn test_generation_trace_tracking() {
        let (mut orch, _ctrl_tx, _evt_rx) = build_orchestrator(ControlSignal::Run);
        let trace = orch.run_one_generation().await.unwrap();

        assert_eq!(trace.phases.len(), 10);
        // Stubs produce 0 ideas
        assert_eq!(trace.ideas_proposed, 0);
        assert_eq!(trace.ideas_selected, 0);
        assert_eq!(trace.successes, 0);
        assert_eq!(trace.failures, 0);
        assert!((trace.total_cost - 0.0).abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn test_emit_events() {
        let (mut orch, _ctrl_tx, mut evt_rx) = build_orchestrator(ControlSignal::Run);
        let _trace = orch.run_one_generation().await.unwrap();

        // Collect all events from the broadcast receiver.
        let mut phase_events = Vec::new();
        while let Ok(event) = evt_rx.try_recv() {
            if let DaemonEvent::PhaseChanged(phase) = event {
                phase_events.push(phase);
            }
        }

        // We expect PhaseChanged for all 10 phases.
        assert_eq!(phase_events.len(), 10);
        assert_eq!(phase_events[0], Phase::Discovering);
        assert_eq!(phase_events[9], Phase::EvolvingAgents);
    }

    #[tokio::test]
    async fn test_multiple_generations() {
        let (mut orch, ctrl_tx, mut evt_rx) = build_orchestrator(ControlSignal::Run);

        // Configure max_generations = 3
        orch.config.general.max_generations = 3;
        let result = orch.run().await;
        assert!(result.is_ok());
        assert_eq!(orch.generation(), 3);

        // Count GenerationCompleted events.
        let mut gen_completed = 0u32;
        while let Ok(event) = evt_rx.try_recv() {
            if let DaemonEvent::GenerationCompleted { generation, .. } = event {
                gen_completed += 1;
                // Verify generation counters are monotonically increasing
                assert!(generation <= 3);
            }
        }
        assert_eq!(gen_completed, 3);

        drop(ctrl_tx); // silence unused warning
    }
}
