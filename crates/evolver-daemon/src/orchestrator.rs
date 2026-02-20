use std::sync::{Arc, Mutex};
use tokio::sync::RwLock;
use thiserror::Error;

use evolver_agents::budget::BudgetConfig as AgentBudgetConfig;
use evolver_agents::loop_engine::{AgentLoopEngine, ApiClient};
use evolver_agents::tools::{
    BashTool, FileEditTool, FileReadTool, FileWriteTool, GlobTool, GrepTool, Tool,
};
use evolver_agents::agents::discovery::{run_discovery, DiscoveryConfig};
use evolver_agents::agents::research::run_research_with_model;
use evolver_agents::agents::failure_analyst::FailureAnalystConfig;
use evolver_agents::agents::ideation::{run_ideation, IdeationConfig, IdeationContext};
use evolver_agents::agents::allocator::{AllocationController, AllocationConfig};
use evolver_agents::agents::integration_tester::{run_integration_test, IntegrationTestConfig};
use evolver_agents::agents::simulated_user::{run_simulated_user, UserPersona};
use evolver_core::config::EvolverConfig;
use evolver_core::db::ProjectDb;
use evolver_core::state::{ActiveWorker, DaemonState};
use evolver_core::types::{
    FailureInsights, IdeaId, IdeaStatus, ImprovementAxis, KnowledgeBrief, MergeMode, Phase, Idea,
};
use evolver_registry::evolution::{
    evolve_generation, EvolutionConfig, GenerationResult as EvoGenerationResult,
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
    #[error("internal error: {0}")]
    Internal(String),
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
    pub branch_name: String,
    pub cost: f64,
}

#[derive(Debug, Clone)]
pub struct ValidationResult {
    pub idea_id: IdeaId,
    pub passed: bool,
    pub details: String,
    pub branch_name: String,
    pub diff: String,
    pub cost: f64,
}

#[derive(Debug, Clone)]
pub struct EvaluationResult {
    pub idea_id: IdeaId,
    pub score: f64,
    pub passed: bool,
    pub feedback: String,
    pub branch_name: String,
    pub diff: String,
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

pub struct Orchestrator<C: ApiClient + Clone> {
    config: EvolverConfig,
    client: C,
    db: Arc<Mutex<ProjectDb>>,
    registry: Arc<Mutex<Registry>>,
    git: Arc<GitManager>,
    state: Arc<RwLock<DaemonState>>,
    control_rx: tokio::sync::watch::Receiver<ControlSignal>,
    event_tx: tokio::sync::broadcast::Sender<DaemonEvent>,
    generation: u32,
}

impl<C: ApiClient + Clone + 'static> Orchestrator<C> {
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
        // Phase 1-2 : Discover / Mine Failures (concurrent)
        // ----------------------------------------------------------------
        let (axes_result, failure_result) = tokio::join!(
            self.phase_discover(),
            self.phase_mine_failures(),
        );

        let axes = axes_result?;
        trace.phases.push(Phase::Discovering);

        let insights = failure_result?;
        trace.phases.push(Phase::MiningFailures);

        // ----------------------------------------------------------------
        // Phase 3 : Research (sequential — uses discovery axes)
        // ----------------------------------------------------------------
        let brief = self.phase_research(&axes).await?;
        trace.phases.push(Phase::Researching);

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
        let selected = self.phase_allocate(ideas, &axes).await?;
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

    // -- phase implementations -----------------------------------------------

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

        let project_path = self.git.project_path().to_path_buf();
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(FileReadTool::new(project_path.clone())),
            Box::new(GlobTool::new(project_path.clone())),
            Box::new(GrepTool::new(project_path)),
        ];

        let config = DiscoveryConfig {
            model: self.config.general.model.clone(),
            ..DiscoveryConfig::default()
        };

        match run_discovery(self.client.clone(), tools, &config).await {
            Ok(output) => {
                // Seed discovered axes into the steering table
                let axis_names: Vec<String> = output.axes.iter().map(|a| a.name.clone()).collect();
                if let Ok(db_guard) = self.db.lock() {
                    let _ = db_guard.seed_steering_axes(&axis_names);
                }
                Ok(output.axes)
            }
            Err(e) => {
                self.emit(DaemonEvent::Error(format!("Discovery failed: {}", e)));
                // Return a minimal fallback axis so the pipeline continues
                Ok(vec![ImprovementAxis {
                    name: "general".to_string(),
                    description: "General improvements".to_string(),
                    relevance: 0.5,
                    current_state: "unknown".to_string(),
                    directions: vec!["quality".to_string()],
                }])
            }
        }
    }

    async fn phase_research(
        &self,
        axes: &[ImprovementAxis],
    ) -> Result<Option<KnowledgeBrief>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Researching));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Researching;
        }

        // Skip research on non-research generations based on frequency config
        if self.generation % self.config.phases.research_frequency != 0
            && self.generation > 1
        {
            return Ok(None);
        }

        let project_path = self.git.project_path().to_path_buf();
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(FileReadTool::new(project_path.clone())),
            Box::new(GlobTool::new(project_path.clone())),
            Box::new(GrepTool::new(project_path)),
        ];

        let budget = AgentBudgetConfig::default();
        let existing_findings = vec![];

        match run_research_with_model(self.client.clone(), tools, budget, axes, &existing_findings, &self.config.general.model).await {
            Ok(output) => Ok(Some(output.brief)),
            Err(e) => {
                self.emit(DaemonEvent::Error(format!("Research failed: {}", e)));
                Ok(None) // Non-fatal: continue without research
            }
        }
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

        // Extract failure records under lock, then drop lock before async work.
        // This avoids holding &ProjectDb (which is !Sync due to rusqlite) across await.
        let failures = {
            let db_guard = self.db.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
            db_guard.list_failure_records()
                .map_err(|e| OrchestratorError::Internal(format!("DB error: {e}")))?
        };

        let config = FailureAnalystConfig::default();

        if failures.len() < config.min_failures_threshold {
            return Ok(None); // Not enough data for analysis
        }

        let project_path = self.git.project_path().to_path_buf();
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(FileReadTool::new(project_path.clone())),
            Box::new(GlobTool::new(project_path)),
        ];

        // Build the prompt from failure data (same as run_failure_analyst does internally)
        let failure_data: Vec<serde_json::Value> = failures
            .iter()
            .map(|f| {
                serde_json::json!({
                    "idea_id": f.idea_id,
                    "reason": f.reason,
                    "details": f.details,
                    "created_at": f.created_at,
                })
            })
            .collect();

        let user_message = format!(
            "Analyze these {} failure records and identify patterns:\n\n{}",
            failures.len(),
            serde_json::to_string_pretty(&failure_data).unwrap_or_default()
        );

        let engine = AgentLoopEngine::new(self.client.clone(), tools, config.budget)
            .with_model(&self.config.general.model);
        match engine.run(&user_message, Some(evolver_agents::agents::failure_analyst::SYSTEM_PROMPT)).await {
            Ok(loop_result) => {
                let text = loop_result.final_text.trim();
                let json_str = if text.starts_with("```") {
                    text.trim_start_matches("```json")
                        .trim_start_matches("```")
                        .trim_end_matches("```")
                        .trim()
                } else {
                    text
                };
                match serde_json::from_str::<FailureInsights>(json_str) {
                    Ok(insights) => Ok(Some(insights)),
                    Err(e) => {
                        self.emit(DaemonEvent::Error(format!("Failed to parse failure insights: {}", e)));
                        Ok(None)
                    }
                }
            }
            Err(e) => {
                self.emit(DaemonEvent::Error(format!("Failure analysis failed: {}", e)));
                Ok(None) // Non-fatal
            }
        }
    }

    async fn phase_ideate(
        &self,
        axes: &[ImprovementAxis],
        brief: &Option<KnowledgeBrief>,
        insights: &Option<FailureInsights>,
    ) -> Result<Vec<Idea>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Ideating));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Ideating;
        }

        // Get active agents from registry
        let agents = {
            let reg_guard = self.registry.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
            let by_role = reg_guard.list_all_agents().unwrap_or_default();
            tracing::info!(agent_count = by_role.len(), "Loaded agents from registry for ideation");
            by_role
        };

        // Read steering weights to include as context for ideation
        let steering_context = {
            let db_guard = self.db.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
            let steering = db_guard.get_steering_axes().unwrap_or_default();
            if steering.is_empty() {
                String::new()
            } else {
                let weights: Vec<String> = steering
                    .iter()
                    .map(|a| format!("{}: {}/10", a.axis, a.weight))
                    .collect();
                format!("\nUser steering priorities: {}", weights.join(", "))
            }
        };

        // Build context from previous phases
        let previous_ideas: Vec<String> = {
            let db_guard = self.db.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
            db_guard
                .list_ideas_by_generation(self.generation.saturating_sub(1))
                .unwrap_or_default()
                .iter()
                .map(|i| i.title.clone())
                .collect()
        };

        let project_summary = if steering_context.is_empty() {
            format!("Project at {}", self.git.project_path().display())
        } else {
            format!(
                "Project at {}{steering_context}",
                self.git.project_path().display()
            )
        };

        let context = IdeationContext {
            project_summary,
            axes: axes.to_vec(),
            research_brief: brief.clone(),
            failure_insights: insights.clone(),
            previous_idea_titles: previous_ideas,
        };

        let budget = AgentBudgetConfig::default();
        let config = IdeationConfig {
            model: self.config.general.model.clone(),
            ..IdeationConfig::default()
        };

        tracing::info!("Starting ideation with {} agents, model={}, budget={:?}", agents.len(), config.model, budget);
        match run_ideation(self.client.clone(), budget, agents, context, config).await {
            Ok(output) => {
                tracing::info!(ideas_count = output.ideas.len(), agents_used = output.agents_used.len(), "Ideation completed");
                // Store ideas in DB and emit events
                let db_guard = self.db.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
                for idea in &output.ideas {
                    let _ = db_guard.insert_idea(idea);
                    self.emit(DaemonEvent::IdeaGenerated {
                        idea_id: idea.id.clone(),
                        title: idea.title.clone(),
                    });
                }
                Ok(output.ideas)
            }
            Err(e) => {
                tracing::error!(error = %e, "Ideation failed");
                self.emit(DaemonEvent::Error(format!("Ideation failed: {}", e)));
                Ok(vec![]) // Empty ideas = skip execution phases
            }
        }
    }

    async fn phase_allocate(
        &self,
        ideas: Vec<Idea>,
        axes: &[ImprovementAxis],
    ) -> Result<Vec<Idea>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Allocating));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Allocating;
        }

        if ideas.is_empty() {
            return Ok(ideas);
        }

        let (explore, exploit) = self.config.budget.explore_exploit_ratio;
        let ratio = explore as f32 / (explore + exploit) as f32;

        let config = AllocationConfig {
            explore_ratio: ratio,
            max_ideas: self.config.general.concurrency as usize,
            adaptive: self.config.budget.adaptive_ratio,
            ..AllocationConfig::default()
        };

        let controller = AllocationController::new(config);
        let result = controller.allocate(ideas, axes, &[], &[]);

        tracing::info!(selected = result.selected.len(), "Allocation completed");
        // Extract the ideas from AllocatedIdea wrappers
        Ok(result.selected.into_iter().map(|ai| ai.idea).collect())
    }

    async fn phase_execute(
        &self,
        ideas: &[Idea],
    ) -> Result<Vec<WorkerResult>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Executing));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Executing;
        }

        if ideas.is_empty() {
            tracing::info!("No ideas to execute, skipping");
            return Ok(vec![]);
        }

        tracing::info!(idea_count = ideas.len(), "Starting execution phase");
        let mut results = Vec::new();
        let concurrency = self.config.general.concurrency as usize;

        // Process ideas in batches of `concurrency`
        for chunk in ideas.chunks(concurrency) {
            if self.should_stop() {
                return Err(OrchestratorError::Stopped);
            }

            let mut handles = Vec::new();

            let worker_timeout = std::time::Duration::from_secs(
                self.config.general.worker_timeout_minutes as u64 * 60
            );

            for idea in chunk {
                let idea = idea.clone();
                let idea_id = idea.id.clone();
                let client = self.client.clone();
                let git = self.git.clone();
                let event_tx = self.event_tx.clone();
                let model = self.config.general.model.clone();
                let state = self.state.clone();

                let handle = tokio::spawn(async move {
                    let result = match tokio::time::timeout(
                        worker_timeout,
                        execute_single_idea(client, git.clone(), &idea, &model, event_tx, state.clone()),
                    ).await {
                        Ok(result) => result,
                        Err(_) => {
                            // Timeout: execute_single_idea was cancelled, so its cleanup
                            // code never ran. Clean up worktree and worker state here.
                            let id_str = idea.id.to_string();
                            let short_id = &id_str[..8.min(id_str.len())];
                            let branch_name = format!("evolver/idea-{short_id}");
                            let _ = git.remove_worktree_keep_branch(&branch_name).await;
                            {
                                let mut st = state.write().await;
                                st.active_workers.retain(|w| w.idea_id != idea.id.to_string());
                            }
                            Err(anyhow::anyhow!("Worker timed out after {} minutes", worker_timeout.as_secs() / 60))
                        }
                    };
                    result
                });
                handles.push((idea_id, handle));
            }

            // Collect results
            for (idea_id, handle) in handles {
                match handle.await {
                    Ok(Ok(result)) => {
                        tracing::info!(idea_id = %idea_id, success = result.success, "Worker completed");
                        results.push(result);
                    }
                    Ok(Err(e)) => {
                        tracing::error!(idea_id = %idea_id, error = %e, "Worker failed");
                        self.emit(DaemonEvent::WorkerCompleted {
                            idea_id: idea_id.clone(),
                            success: false,
                        });
                        self.emit(DaemonEvent::Error(format!(
                            "Worker failed for {}: {}", idea_id, e
                        )));
                    }
                    Err(e) => {
                        tracing::error!(idea_id = %idea_id, error = %e, "Worker panicked");
                        self.emit(DaemonEvent::Error(format!(
                            "Worker panicked for {}: {}", idea_id, e
                        )));
                    }
                }
            }
        }

        Ok(results)
    }

    async fn phase_validate(
        &self,
        results: &[WorkerResult],
    ) -> Result<Vec<ValidationResult>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Validating));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Validating;
        }

        let successful_results: Vec<_> = results.iter().filter(|r| r.success).collect();
        if successful_results.is_empty() {
            return Ok(vec![]);
        }

        let mut validations = Vec::new();

        for result in &successful_results {
            if self.should_stop() {
                return Err(OrchestratorError::Stopped);
            }

            // Check out the worker's existing branch into a worktree for testing
            let worktree_path = match self.git.checkout_worktree_branch(&result.branch_name).await {
                Ok(p) => p,
                Err(e) => {
                    validations.push(ValidationResult {
                        idea_id: result.idea_id.clone(),
                        passed: false,
                        details: format!("Failed to checkout branch worktree: {}", e),
                        branch_name: result.branch_name.clone(),
                        diff: result.diff.clone(),
                        cost: 0.0,
                    });
                    continue;
                }
            };

            let tools: Vec<Box<dyn Tool>> = vec![
                Box::new(BashTool::new(worktree_path.clone())),
                Box::new(FileReadTool::new(worktree_path.clone())),
                Box::new(GlobTool::new(worktree_path.clone())),
            ];

            let budget = AgentBudgetConfig {
                max_turns: 10,
                max_cost_usd: 1.0,
                ..AgentBudgetConfig::default()
            };

            let config = IntegrationTestConfig::default();

            let validation = match run_integration_test(
                self.client.clone(),
                tools,
                budget,
                &worktree_path,
                config,
                None,
                &self.config.general.model,
            ).await {
                Ok(test_result) => {
                    let validation_cost = test_result.loop_result
                        .as_ref()
                        .map(|lr| lr.token_usage.cost_usd)
                        .unwrap_or(0.0);
                    ValidationResult {
                        idea_id: result.idea_id.clone(),
                        passed: test_result.passed,
                        details: test_result.summary,
                        branch_name: result.branch_name.clone(),
                        diff: result.diff.clone(),
                        cost: result.cost + validation_cost,
                    }
                },
                Err(e) => ValidationResult {
                    idea_id: result.idea_id.clone(),
                    passed: false,
                    details: format!("Test runner error: {}", e),
                    branch_name: result.branch_name.clone(),
                    diff: result.diff.clone(),
                    cost: result.cost,
                },
            };

            // Remove worktree but keep branch for merge phase
            let _ = self.git.remove_worktree_keep_branch(&result.branch_name).await;
            validations.push(validation);
        }

        Ok(validations)
    }

    async fn phase_evaluate(
        &self,
        results: &[ValidationResult],
    ) -> Result<Vec<EvaluationResult>, OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Evaluating));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Evaluating;
        }

        let passed_results: Vec<_> = results.iter().filter(|r| r.passed).collect();
        if passed_results.is_empty() {
            // Return failed evaluations for ideas that didn't pass validation
            return Ok(results.iter().map(|r| EvaluationResult {
                idea_id: r.idea_id.clone(),
                score: 0.0,
                passed: false,
                feedback: r.details.clone(),
                branch_name: r.branch_name.clone(),
                diff: r.diff.clone(),
                cost: r.cost,
            }).collect());
        }

        let persona = UserPersona {
            name: "Project Maintainer".to_string(),
            description: "A senior developer who maintains this project".to_string(),
            mission: "Keep the codebase clean, performant, and well-tested".to_string(),
            workflow_tasks: vec![
                "Review code changes for quality".to_string(),
                "Ensure changes align with project goals".to_string(),
            ],
        };

        let budget = AgentBudgetConfig {
            max_turns: 15,
            max_cost_usd: 1.0,
            ..AgentBudgetConfig::default()
        };

        let mut evaluations = Vec::new();

        for result in results {
            let evaluation = if result.passed {
                // Use the actual code diff for evaluation; fall back to
                // the test summary if no diff is available.
                let diff_text = if result.diff.is_empty() {
                    &result.details
                } else {
                    &result.diff
                };
                match run_simulated_user(
                    self.client.clone(),
                    &persona,
                    self.git.project_path(),
                    diff_text,
                    budget.clone(),
                    &self.config.general.model,
                ).await {
                    Ok(output) => {
                        let eval_cost = output.agent_result.token_usage.cost_usd;
                        EvaluationResult {
                            idea_id: result.idea_id.clone(),
                            score: output.scores.aggregate_score as f64,
                            passed: output.scores.aggregate_score >= 0.5,
                            feedback: output.scores.feedback,
                            branch_name: result.branch_name.clone(),
                            diff: result.diff.clone(),
                            cost: result.cost + eval_cost,
                        }
                    },
                    Err(e) => EvaluationResult {
                        idea_id: result.idea_id.clone(),
                        score: 0.0,
                        passed: false,
                        feedback: format!("Evaluation error: {}", e),
                        branch_name: result.branch_name.clone(),
                        diff: result.diff.clone(),
                        cost: result.cost,
                    },
                }
            } else {
                EvaluationResult {
                    idea_id: result.idea_id.clone(),
                    score: 0.0,
                    passed: false,
                    feedback: result.details.clone(),
                    branch_name: result.branch_name.clone(),
                    diff: result.diff.clone(),
                    cost: result.cost,
                }
            };

            evaluations.push(evaluation);
        }

        Ok(evaluations)
    }

    async fn phase_review(
        &self,
        results: &[EvaluationResult],
    ) -> Result<(), OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::Reviewing));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::Reviewing;
        }

        // Read merge mode from DB
        let merge_mode = {
            let db_guard = self.db.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
            db_guard.get_merge_mode().unwrap_or(MergeMode::Auto)
        };

        // Step 1: Perform git operations (merge/delete) WITHOUT holding the DB lock.
        // Collect outcomes so we can update the DB afterward.
        struct ReviewOutcome {
            idea_id: IdeaId,
            merged: bool,
            merge_pending: bool,
            failure_reason: Option<String>,
        }

        let mut outcomes = Vec::with_capacity(results.len());
        for result in results {
            if result.passed && !result.branch_name.is_empty() {
                match merge_mode {
                    MergeMode::Auto => {
                        match self.git.merge_branch(&result.branch_name).await {
                            Ok(()) => {
                                outcomes.push(ReviewOutcome {
                                    idea_id: result.idea_id.clone(),
                                    merged: true,
                                    merge_pending: false,
                                    failure_reason: None,
                                });
                            }
                            Err(e) => {
                                self.emit(DaemonEvent::Error(format!(
                                    "Merge conflict for {}: {}",
                                    result.idea_id, e
                                )));
                                outcomes.push(ReviewOutcome {
                                    idea_id: result.idea_id.clone(),
                                    merged: false,
                                    merge_pending: false,
                                    failure_reason: Some(format!("Merge failed: {}", e)),
                                });
                            }
                        }
                    }
                    MergeMode::Manual => {
                        // Don't merge — set to MergePending, keep branch alive
                        outcomes.push(ReviewOutcome {
                            idea_id: result.idea_id.clone(),
                            merged: false,
                            merge_pending: true,
                            failure_reason: None,
                        });
                    }
                }
            } else if result.passed {
                // Passed but no branch (shouldn't happen normally)
                outcomes.push(ReviewOutcome {
                    idea_id: result.idea_id.clone(),
                    merged: true,
                    merge_pending: false,
                    failure_reason: None,
                });
            } else {
                outcomes.push(ReviewOutcome {
                    idea_id: result.idea_id.clone(),
                    merged: false,
                    merge_pending: false,
                    failure_reason: Some(result.feedback.clone()),
                });
            }

            // Only delete branch if not merge-pending
            let is_pending = outcomes.last().map_or(false, |o| o.merge_pending);
            if !result.branch_name.is_empty() && !is_pending {
                let _ = self.git.delete_branch(&result.branch_name).await;
            }
        }

        // Step 2: Update DB under lock (brief, no I/O)
        {
            let db_guard = self.db.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
            for (outcome, result) in outcomes.iter().zip(results.iter()) {
                if outcome.merged {
                    let _ = db_guard.update_idea_status(&outcome.idea_id, IdeaStatus::Merged);
                } else if outcome.merge_pending {
                    let _ = db_guard.update_idea_status(&outcome.idea_id, IdeaStatus::MergePending);
                } else {
                    let _ = db_guard.update_idea_status(&outcome.idea_id, IdeaStatus::Failed);
                    let reason = if result.passed { "merge_conflict" } else { "evaluation_failed" };
                    if let Some(ref details) = outcome.failure_reason {
                        let _ = db_guard.insert_failure_record(&outcome.idea_id, reason, details);
                    }
                }
            }
        }

        // Step 3: Update daemon state counters (use outcomes for merge truth,
        // results for cost).
        {
            let mut st = self.state.write().await;
            for outcome in &outcomes {
                if outcome.merged {
                    st.total_ideas_merged += 1;
                } else if !outcome.merge_pending {
                    st.total_ideas_failed += 1;
                }
                // merge_pending ideas are not counted as failed or merged yet
            }
            for result in results {
                st.total_cost_usd += result.cost;
            }
        }

        Ok(())
    }

    async fn phase_evolve(
        &self,
        results: &[EvaluationResult],
    ) -> Result<(), OrchestratorError> {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        self.emit(DaemonEvent::PhaseChanged(Phase::EvolvingAgents));
        {
            let mut st = self.state.write().await;
            st.phase = Phase::EvolvingAgents;
        }

        // Get all agents from registry
        let agents = {
            let reg_guard = self.registry.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
            reg_guard.list_all_agents().unwrap_or_default()
        };

        if agents.is_empty() {
            return Ok(());
        }

        // Build generation results per agent from DB ideas
        let ideas = {
            let db_guard = self.db.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;
            db_guard.list_ideas_by_generation(self.generation).unwrap_or_default()
        };

        let mut agent_results: std::collections::HashMap<
            evolver_core::types::AgentId,
            EvoGenerationResult,
        > = std::collections::HashMap::new();

        for idea in &ideas {
            let entry = agent_results
                .entry(idea.source_agent_id)
                .or_insert_with(|| EvoGenerationResult {
                    agent_id: idea.source_agent_id,
                    ideas_proposed: 0,
                    ideas_merged: 0,
                    avg_quality: 0.0,
                    total_cost: 0.0,
                });
            entry.ideas_proposed += 1;

            // Check if this idea passed evaluation
            if let Some(eval) = results.iter().find(|r| r.idea_id == idea.id) {
                if eval.passed {
                    entry.ideas_merged += 1;
                }
                entry.avg_quality += eval.score as f32;
                entry.total_cost += eval.cost;
            }
        }

        // Normalize avg_quality
        for result in agent_results.values_mut() {
            if result.ideas_proposed > 0 {
                result.avg_quality /= result.ideas_proposed as f32;
            }
        }

        let gen_results: Vec<_> = agent_results.into_values().collect();
        let evo_config = EvolutionConfig::default();
        let outcome = evolve_generation(&agents, &gen_results, &evo_config);

        // Apply evolution: retire and register in registry
        let reg_guard = self.registry.lock().map_err(|e| OrchestratorError::Internal(format!("lock poisoned: {e}")))?;

        for agent_id in &outcome.retired {
            let _ = reg_guard.retire_agent(agent_id);
        }

        for mutation in &outcome.mutations {
            let _ = reg_guard.register_agent(&mutation.child);
        }

        Ok(())
    }

    /// Current generation counter (useful for tests).
    pub fn generation(&self) -> u32 {
        self.generation
    }
}

// ---------------------------------------------------------------------------
// Free function: execute a single idea in a worktree
// ---------------------------------------------------------------------------

async fn execute_single_idea<C: ApiClient + Clone>(
    client: C,
    git: Arc<GitManager>,
    idea: &Idea,
    model: &str,
    event_tx: tokio::sync::broadcast::Sender<DaemonEvent>,
    state: Arc<RwLock<DaemonState>>,
) -> Result<WorkerResult, anyhow::Error> {
    let id_str = idea.id.to_string();
    let short_id = &id_str[..8.min(id_str.len())];
    let branch_name = format!("evolver/idea-{short_id}");

    tracing::info!(idea_title = %idea.title, branch = %branch_name, "Creating worktree for idea");
    // Create worktree on a new branch
    let worktree_path = git.create_worktree_branch(&branch_name).await?;
    tracing::info!(worktree = %worktree_path.display(), "Worktree created");

    // Emit worker started
    let worker = ActiveWorker {
        idea_id: idea.id.to_string(),
        title: idea.title.clone(),
        progress: 0.0,
        pool: format!("{:?}", idea.pool),
        started_at: chrono::Utc::now(),
    };
    let _ = event_tx.send(DaemonEvent::WorkerStarted(worker.clone()));

    // Track active worker in daemon state
    {
        let mut st = state.write().await;
        st.active_workers.push(worker);
    }

    // Build sandboxed tools
    let tools: Vec<Box<dyn Tool>> = vec![
        Box::new(FileReadTool::new(worktree_path.clone())),
        Box::new(FileWriteTool::new(worktree_path.clone())),
        Box::new(FileEditTool::new(worktree_path.clone())),
        Box::new(GlobTool::new(worktree_path.clone())),
        Box::new(GrepTool::new(worktree_path.clone())),
        Box::new(BashTool::new(worktree_path)),
    ];

    let budget = AgentBudgetConfig {
        max_turns: 20,
        max_input_tokens: 500_000,
        max_output_tokens: 100_000,
        max_cost_usd: 2.0,
    };

    let system_prompt = format!(
        "You are a skilled software engineer implementing a specific improvement. \
         Your task: {}\n\nDescription: {}\n\nRationale: {}\n\n\
         Files likely affected: {}\n\n\
         Instructions:\n\
         1. Read and understand the relevant code first\n\
         2. Make the changes described above\n\
         3. Keep changes minimal and focused\n\
         4. Ensure the code compiles and existing tests pass\n\
         5. Do NOT add unnecessary comments or documentation",
        idea.title,
        idea.description,
        idea.rationale,
        idea.files_likely_affected.iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
    );

    let engine = AgentLoopEngine::new(client, tools, budget)
        .with_model(model);
    let user_msg = format!("Implement this improvement: {}", idea.title);

    let loop_result = engine.run(&user_msg, Some(&system_prompt)).await;

    // On success: commit and diff while worktree still has changes
    let worker_result = match loop_result {
        Ok(loop_result) => {
            // Commit all changes in the worktree to the branch
            let _ = git.commit_worktree(
                &branch_name,
                &format!("evolver: implement {}", idea.title),
            ).await;

            // Get diff of the branch against main
            let diff = git.diff_worktree(&format!("idea-{short_id}")).await.unwrap_or_default();

            let success = !diff.is_empty();
            let cost = loop_result.token_usage.cost_usd;
            tracing::info!(
                idea_title = %idea.title,
                diff_empty = diff.is_empty(),
                terminated_early = loop_result.terminated_early,
                termination_reason = ?loop_result.termination_reason,
                turns = loop_result.turns,
                cost_usd = cost,
                success = success,
                "Worker execution result"
            );

            Ok(WorkerResult {
                idea_id: idea.id.clone(),
                success,
                diff,
                branch_name: branch_name.clone(),
                cost,
            })
        }
        Err(e) => Err(e),
    };

    // Always clean up worktree and worker state — runs regardless of success or failure
    let _ = git.remove_worktree_keep_branch(&branch_name).await;
    {
        let mut st = state.write().await;
        st.active_workers.retain(|w| w.idea_id != idea.id.to_string());
    }

    // Emit completion event if we have a result
    if let Ok(ref result) = worker_result {
        let _ = event_tx.send(DaemonEvent::WorkerCompleted {
            idea_id: idea.id.clone(),
            success: result.success,
        });
    }

    Ok(worker_result?)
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

        // Consume TempDir so the directory outlives the test (.keep()
        // prevents automatic cleanup).
        let _keep = tmp.keep();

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
        // With real agents but mock API client returning "{}", ideation
        // produces 0 ideas (parse failure is non-fatal)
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
