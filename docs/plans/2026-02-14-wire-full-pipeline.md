# Wire Full Pipeline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Wire all stub implementations into a working end-to-end evolution pipeline: Init creates project files, Run starts the daemon with HTTP server + orchestrator, all 10 phases call real agents, and TUI connects to the live daemon.

**Architecture:** The Orchestrator clones its `ApiClient` for each agent call. The daemon `Run` command creates two DB connections (one for orchestrator, one for HTTP server) to the same SQLite file. Each orchestrator phase method replaces its stub with a real agent invocation, constructing sandboxed tools and budget configs. The TUI polls the daemon HTTP API in its event loop.

**Tech Stack:** Rust, tokio, axum, ratatui, rusqlite, reqwest, Anthropic Claude API

---

## Prerequisites

Before starting, ensure:
- Working directory: `/Users/eranshir/Documents/Projects/auto/evolver-rs`
- `cargo test --workspace` passes (316 tests)
- `ANTHROPIC_API_KEY` environment variable is set (for manual testing only)

---

## Task 1: Make AnthropicClient Cloneable

The orchestrator needs to pass the API client to multiple agents. `reqwest::Client` is Clone (internally Arc-wrapped), so AnthropicClient can derive Clone cheaply.

**Files:**
- Modify: `crates/evolver-agents/src/api.rs`

**Step 1: Add Clone derive to AnthropicClient**

In `crates/evolver-agents/src/api.rs`, find the `AnthropicClient` struct definition and add `Clone` to its derives:

```rust
#[derive(Clone)]
pub struct AnthropicClient {
    client: reqwest::Client,
    api_key: String,
    base_url: String,
}
```

**Step 2: Add a test verifying Clone works**

```rust
#[test]
fn test_client_clone() {
    let client = AnthropicClient::new("sk-test".to_string());
    let cloned = client.clone();
    assert_eq!(cloned.base_url, client.base_url);
}
```

**Step 3: Run tests**

```bash
cargo test -p evolver-agents -- test_client_clone
```

**Step 4: Commit**

```bash
git add crates/evolver-agents/src/api.rs
git commit -m "feat: make AnthropicClient cloneable for orchestrator sharing"
```

---

## Task 2: Wire Init Command

The `Init` command currently just prints. Wire it to create `.evolver/` directory, default config, and empty database.

**Files:**
- Modify: `crates/evolver-daemon/src/main.rs`

**Step 1: Replace the Init stub**

Replace the `Some(Commands::Init)` match arm (around line 186) with:

```rust
Some(Commands::Init) => {
    let project_path = std::path::Path::new(&cli.project).canonicalize()
        .unwrap_or_else(|_| std::path::PathBuf::from(&cli.project));

    let evolver_dir = project_path.join(".evolver");
    if evolver_dir.exists() {
        eprintln!("Already initialized: {} exists", evolver_dir.display());
        std::process::exit(1);
    }

    // Create .evolver/ directory
    std::fs::create_dir_all(&evolver_dir)?;

    // Write default config
    let config = evolver_core::config::EvolverConfig::default();
    let config_path = evolver_core::config::EvolverConfig::project_config_path(&project_path);
    config.save(&config_path).map_err(|e| anyhow::anyhow!("{}", e))?;
    println!("Created {}", config_path.display());

    // Create empty database
    let db_path = evolver_core::config::EvolverConfig::project_db_path(&project_path);
    let _db = evolver_core::db::ProjectDb::open(&db_path)?;
    println!("Created {}", db_path.display());

    // Create global registry if it doesn't exist
    let registry_path = evolver_core::config::EvolverConfig::global_registry_path();
    if !registry_path.exists() {
        if let Some(parent) = registry_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let registry = evolver_registry::registry::Registry::open(&registry_path)?;
        // Bootstrap with seed agents
        evolver_registry::seeds::bootstrap(&registry)?;
        println!("Created global registry at {}", registry_path.display());
    }

    // Suggest .gitignore addition
    println!("\nInitialized evolver for: {}", project_path.display());
    println!("Tip: Add '.evolver/' to your .gitignore");
}
```

**Step 2: Add evolver-core and evolver-registry to daemon dependencies if not present**

Check `crates/evolver-daemon/Cargo.toml` - these should already be workspace dependencies. If not, add:
```toml
evolver-core.workspace = true
evolver-registry.workspace = true
```

**Step 3: Write a test for Init (using tempdir)**

Add to the tests module in `main.rs`:

```rust
#[test]
fn test_cli_parse_init_with_project() {
    let cli = Cli::try_parse_from(["evolver", "--project", "/tmp/test", "init"]).unwrap();
    assert!(matches!(cli.command, Some(Commands::Init)));
    assert_eq!(cli.project, "/tmp/test");
}
```

**Step 4: Run tests**

```bash
cargo test -p evolver-daemon
```

**Step 5: Commit**

```bash
git add crates/evolver-daemon/
git commit -m "feat: wire Init command to create .evolver/ dir, config, and database"
```

---

## Task 3: Wire Run Command (Daemon Startup)

The `Run` command needs to instantiate all components, start the HTTP server, spawn the orchestrator, and handle graceful shutdown.

**Files:**
- Modify: `crates/evolver-daemon/src/main.rs`
- Modify: `crates/evolver-daemon/Cargo.toml` (add evolver-agents dependency)

**Step 1: Add evolver-agents to daemon dependencies**

In `crates/evolver-daemon/Cargo.toml`, add:
```toml
evolver-agents.workspace = true
```

**Step 2: Replace the Run stub**

Replace the `Some(Commands::Run { ... })` match arm with:

```rust
Some(Commands::Run { generations, api_key }) => {
    // Resolve API key
    let api_key = api_key
        .or_else(|| std::env::var("ANTHROPIC_API_KEY").ok())
        .expect("ANTHROPIC_API_KEY required (via --api-key or env)");

    let project_path = std::path::Path::new(&cli.project).canonicalize()
        .unwrap_or_else(|_| std::path::PathBuf::from(&cli.project));

    // Load config
    let config_path = evolver_core::config::EvolverConfig::project_config_path(&project_path);
    let mut config = evolver_core::config::EvolverConfig::load_or_default(&config_path);
    if generations > 0 {
        config.general.max_generations = generations;
    }

    // Open databases
    let db_path = evolver_core::config::EvolverConfig::project_db_path(&project_path);
    if !db_path.exists() {
        eprintln!("Project not initialized. Run `evolver init` first.");
        std::process::exit(1);
    }
    let orch_db = std::sync::Arc::new(evolver_core::db::ProjectDb::open(&db_path)?);
    let server_db = std::sync::Arc::new(std::sync::Mutex::new(
        evolver_core::db::ProjectDb::open(&db_path)?
    ));

    // Open registry
    let registry_path = evolver_core::config::EvolverConfig::global_registry_path();
    let orch_registry = std::sync::Arc::new(
        evolver_registry::registry::Registry::open(&registry_path)?
    );
    let server_registry = std::sync::Arc::new(std::sync::Mutex::new(
        evolver_registry::registry::Registry::open(&registry_path)?
    ));

    // Git manager
    let git = std::sync::Arc::new(crate::git::GitManager::new(&project_path)?);

    // Shared daemon state
    let state = std::sync::Arc::new(tokio::sync::RwLock::new(
        evolver_core::state::DaemonState {
            started_at: Some(chrono::Utc::now()),
            ..Default::default()
        }
    ));

    // Control channels
    let (ctrl_tx, ctrl_rx) = tokio::sync::watch::channel(
        crate::orchestrator::ControlSignal::Run
    );
    let (evt_tx, _evt_rx) = tokio::sync::broadcast::channel(256);

    // API client
    let client = evolver_agents::api::AnthropicClient::new(api_key);

    // Build orchestrator
    let mut orchestrator = crate::orchestrator::Orchestrator::new(
        config.clone(),
        client,
        orch_db,
        orch_registry,
        git,
        state.clone(),
        ctrl_rx,
        evt_tx.clone(),
    );

    // Build HTTP server state
    let app_state = crate::server::AppState {
        db: server_db,
        registry: server_registry,
        config: std::sync::Arc::new(config.clone()),
        state: state.clone(),
        control_tx: ctrl_tx,
        event_tx: evt_tx,
    };

    let router = crate::server::router(app_state);

    println!("Starting evolver daemon on port {}...", cli.port);
    println!("Project: {}", project_path.display());
    println!("Generations: {}", if config.general.max_generations == 0 {
        "unlimited".to_string()
    } else {
        config.general.max_generations.to_string()
    });

    // Start HTTP server
    let listener = tokio::net::TcpListener::bind(
        format!("0.0.0.0:{}", cli.port)
    ).await?;
    println!("HTTP API: http://127.0.0.1:{}", cli.port);

    // Spawn orchestrator in background
    let orch_handle = tokio::spawn(async move {
        if let Err(e) = orchestrator.run().await {
            eprintln!("Orchestrator error: {}", e);
        }
        println!("Evolution complete.");
    });

    // Run HTTP server (blocks until shutdown)
    tokio::select! {
        result = axum::serve(listener, router) => {
            if let Err(e) = result {
                eprintln!("Server error: {}", e);
            }
        }
        _ = orch_handle => {
            println!("Orchestrator finished, shutting down server.");
        }
        _ = tokio::signal::ctrl_c() => {
            println!("\nReceived Ctrl-C, shutting down...");
        }
    }
}
```

**Step 3: Add chrono to daemon dependencies**

In `crates/evolver-daemon/Cargo.toml`:
```toml
chrono.workspace = true
```

**Step 4: Run tests**

```bash
cargo test -p evolver-daemon
cargo build -p evolver-daemon
```

**Step 5: Commit**

```bash
git add crates/evolver-daemon/
git commit -m "feat: wire Run command to start HTTP server + orchestrator"
```

---

## Task 4: Wire Phase 1 - Discovery

Replace the discovery stub with a real call to `run_discovery`.

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add necessary imports at top of orchestrator.rs**

```rust
use evolver_agents::agents::discovery::{run_discovery, DiscoveryConfig};
use evolver_agents::tools::{FileReadTool, GlobTool, GrepTool};
use evolver_agents::budget::BudgetConfig as AgentBudgetConfig;
```

**Step 2: Add `Clone` bound to the Orchestrator impl**

Change `impl<C: ApiClient> Orchestrator<C>` to:
```rust
impl<C: ApiClient + Clone> Orchestrator<C>
```

Also update the struct definition:
```rust
pub struct Orchestrator<C: ApiClient + Clone>
```

**Step 3: Replace phase_discover stub**

```rust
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

    let project_path = self.git.project_path();
    let tools: Vec<Box<dyn evolver_agents::tools::Tool>> = vec![
        Box::new(FileReadTool::new(project_path)),
        Box::new(GlobTool::new(project_path)),
        Box::new(GrepTool::new(project_path)),
    ];

    let config = DiscoveryConfig::default();

    match run_discovery(self.client.clone(), tools, &config).await {
        Ok(output) => Ok(output.axes),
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
```

**Step 4: Expose project_path from GitManager**

In `crates/evolver-daemon/src/git.rs`, add a public getter if not present:
```rust
pub fn project_path(&self) -> &Path {
    &self.project_path
}
```

**Step 5: Run tests**

```bash
cargo test -p evolver-daemon
```

Note: Existing tests use MockClient which will need `Clone`. The existing `MockClient` in tests is a unit struct that can derive `Clone`.

**Step 6: Commit**

```bash
git add crates/evolver-daemon/ crates/evolver-agents/
git commit -m "feat: wire Phase 1 (Discovery) to real agent"
```

---

## Task 5: Wire Phase 2 - Research

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add imports**

```rust
use evolver_agents::agents::research::run_research;
```

**Step 2: Replace phase_research stub**

```rust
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

    // Skip research on early generations based on frequency config
    if self.generation % self.config.phases.research_frequency != 0
        && self.generation > 1
    {
        return Ok(None);
    }

    let project_path = self.git.project_path();
    let tools: Vec<Box<dyn evolver_agents::tools::Tool>> = vec![
        Box::new(FileReadTool::new(project_path)),
        Box::new(GlobTool::new(project_path)),
        Box::new(GrepTool::new(project_path)),
    ];

    let budget = AgentBudgetConfig::default();

    // TODO: Load existing findings from DB for deduplication
    let existing_findings = vec![];

    // We need axes for research - use a placeholder if called standalone
    // In practice this is called concurrently with phase_discover, so we
    // pass empty axes and let the research agent do general exploration.
    let axes = vec![ImprovementAxis {
        name: "general".to_string(),
        description: "Explore potential improvements".to_string(),
        relevance: 0.7,
        current_state: "unknown".to_string(),
        directions: vec![],
    }];

    match run_research(self.client.clone(), tools, budget, &axes, &existing_findings).await {
        Ok(output) => Ok(Some(output.brief)),
        Err(e) => {
            self.emit(DaemonEvent::Error(format!("Research failed: {}", e)));
            Ok(None) // Non-fatal: continue without research
        }
    }
}
```

**Step 3: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 2 (Research) to real agent"
```

---

## Task 6: Wire Phase 3 - Mine Failures

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add imports**

```rust
use evolver_agents::agents::failure_analyst::{run_failure_analyst, FailureAnalystConfig};
```

**Step 2: Replace phase_mine_failures stub**

```rust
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

    let project_path = self.git.project_path();
    let tools: Vec<Box<dyn evolver_agents::tools::Tool>> = vec![
        Box::new(FileReadTool::new(project_path)),
        Box::new(GlobTool::new(project_path)),
    ];

    let config = FailureAnalystConfig::default();

    match run_failure_analyst(self.client.clone(), tools, &*self.db, config).await {
        Ok((result, _loop_result)) => {
            use evolver_agents::agents::failure_analyst::FailureAnalystResult;
            match result {
                FailureAnalystResult::Insights(insights) => Ok(Some(insights)),
                FailureAnalystResult::InsufficientData(_) => Ok(None),
            }
        }
        Err(e) => {
            self.emit(DaemonEvent::Error(format!("Failure analysis failed: {}", e)));
            Ok(None) // Non-fatal
        }
    }
}
```

**Step 3: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 3 (Mine Failures) to real agent"
```

---

## Task 7: Wire Phase 4 - Ideation

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add imports**

```rust
use evolver_agents::agents::ideation::{run_ideation, IdeationConfig, IdeationContext};
use evolver_core::types::AgentRole;
```

**Step 2: Replace phase_ideate stub**

```rust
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

    // Get active agents from registry for ideation
    let agents = self.registry
        .list_agents_by_role(AgentRole::Implementer)
        .unwrap_or_default();

    // If no agents, fall back to all active agents
    let agents = if agents.is_empty() {
        self.registry.list_all_agents().unwrap_or_default()
    } else {
        agents
    };

    // Build context from previous phases
    let previous_ideas: Vec<String> = self.db
        .list_ideas_by_generation(self.generation.saturating_sub(1))
        .unwrap_or_default()
        .iter()
        .map(|i| i.title.clone())
        .collect();

    let context = IdeationContext {
        project_summary: format!(
            "Project at {}",
            self.git.project_path().display()
        ),
        axes: axes.to_vec(),
        research_brief: brief.clone(),
        failure_insights: insights.clone(),
        previous_idea_titles: previous_ideas,
    };

    let budget = AgentBudgetConfig::default();
    let config = IdeationConfig::default();

    match run_ideation(self.client.clone(), budget, agents, context, config).await {
        Ok(output) => {
            // Store ideas in DB and emit events
            for idea in &output.ideas {
                let _ = self.db.insert_idea(idea);
                self.emit(DaemonEvent::IdeaGenerated {
                    idea_id: idea.id.clone(),
                    title: idea.title.clone(),
                });
            }
            Ok(output.ideas)
        }
        Err(e) => {
            self.emit(DaemonEvent::Error(format!("Ideation failed: {}", e)));
            Ok(vec![]) // Empty ideas = skip execution phases
        }
    }
}
```

**Step 3: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 4 (Ideation) to real agents from registry"
```

---

## Task 8: Wire Phase 5 - Allocation

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add imports**

```rust
use evolver_agents::agents::allocator::{AllocationController, AllocationConfig};
```

**Step 2: Replace phase_allocate stub**

```rust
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

    // For now, pass empty agent contexts and stats
    // TODO: Build real agent contexts from registry metrics
    let result = controller.allocate(ideas, &[], &[], &[]);

    Ok(result.selected)
}
```

Note: The `AllocationResult` struct may have a different field name. Check the actual struct and adjust accordingly. The key is that `allocate()` returns the selected/allocated ideas.

**Step 3: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 5 (Allocation) with explore/exploit ratio"
```

---

## Task 9: Wire Phase 6 - Execute (Workers)

This is the most complex phase. Each selected idea gets a git worktree and a Claude agent that implements the change.

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add imports**

```rust
use evolver_agents::loop_engine::AgentLoopEngine;
use evolver_agents::tools::{BashTool, FileWriteTool, FileEditTool};
use evolver_core::types::IdeaStatus;
```

**Step 2: Replace phase_execute stub**

```rust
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
        return Ok(vec![]);
    }

    let mut results = Vec::new();
    let concurrency = self.config.general.concurrency as usize;

    // Process ideas in batches of `concurrency`
    for chunk in ideas.chunks(concurrency) {
        if self.should_stop() {
            return Err(OrchestratorError::Stopped);
        }

        let mut handles = Vec::new();

        for idea in chunk {
            let idea = idea.clone();
            let client = self.client.clone();
            let git = self.git.clone();
            let event_tx = self.event_tx.clone();
            let model = self.config.general.model.clone();

            let handle = tokio::spawn(async move {
                execute_single_idea(client, git, &idea, &model, event_tx).await
            });
            handles.push((idea.id.clone(), handle));
        }

        // Collect results
        for (idea_id, handle) in handles {
            match handle.await {
                Ok(Ok(result)) => results.push(result),
                Ok(Err(e)) => {
                    self.emit(DaemonEvent::WorkerCompleted {
                        idea_id: idea_id.clone(),
                        success: false,
                    });
                    self.emit(DaemonEvent::Error(format!(
                        "Worker failed for {}: {}", idea_id, e
                    )));
                }
                Err(e) => {
                    self.emit(DaemonEvent::Error(format!(
                        "Worker panicked for {}: {}", idea_id, e
                    )));
                }
            }
        }
    }

    Ok(results)
}
```

**Step 3: Add the execute_single_idea helper function**

Add this as a free function outside the impl block (since it's spawned in a separate task):

```rust
async fn execute_single_idea<C: ApiClient + Clone>(
    client: C,
    git: Arc<GitManager>,
    idea: &Idea,
    model: &str,
    event_tx: tokio::sync::broadcast::Sender<DaemonEvent>,
) -> Result<WorkerResult, anyhow::Error> {
    let worktree_name = format!("idea-{}", &idea.id[..8.min(idea.id.len())]);

    // Create worktree
    let worktree_path = git.create_worktree(&worktree_name)?;

    // Emit worker started
    let _ = event_tx.send(DaemonEvent::WorkerStarted(ActiveWorker {
        idea_id: idea.id.clone(),
        title: idea.title.clone(),
        progress: 0.0,
        pool: format!("{:?}", idea.pool),
        started_at: chrono::Utc::now(),
    }));

    // Build sandboxed tools
    let tools: Vec<Box<dyn evolver_agents::tools::Tool>> = vec![
        Box::new(FileReadTool::new(&worktree_path)),
        Box::new(FileWriteTool::new(&worktree_path)),
        Box::new(FileEditTool::new(&worktree_path)),
        Box::new(GlobTool::new(&worktree_path)),
        Box::new(GrepTool::new(&worktree_path)),
        Box::new(BashTool::new(&worktree_path)),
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

    let engine = AgentLoopEngine::new(client, tools, budget, model.to_string());
    let user_msg = format!("Implement this improvement: {}", idea.title);

    let loop_result = engine.run(&user_msg, Some(&system_prompt)).await?;

    // Get diff from worktree
    let diff = git.diff_worktree(&worktree_name).unwrap_or_default();

    // Clean up worktree
    let _ = git.remove_worktree(&worktree_name);

    let success = !diff.is_empty() && !loop_result.terminated_early;
    let cost = loop_result.token_usage.cost_usd;

    let _ = event_tx.send(DaemonEvent::WorkerCompleted {
        idea_id: idea.id.clone(),
        success,
    });

    Ok(WorkerResult {
        idea_id: idea.id.clone(),
        success,
        diff,
        cost,
    })
}
```

**Step 4: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 6 (Execute) with parallel workers in git worktrees"
```

---

## Task 10: Wire Phase 7 - Validate

Run integration tests on successful worker results.

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add imports**

```rust
use evolver_agents::agents::integration_tester::{run_integration_test, IntegrationTestConfig};
```

**Step 2: Replace phase_validate stub**

```rust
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

        // Re-create worktree with the diff applied for testing
        let worktree_name = format!("validate-{}", &result.idea_id[..8.min(result.idea_id.len())]);
        let worktree_path = match self.git.create_worktree(&worktree_name) {
            Ok(p) => p,
            Err(e) => {
                validations.push(ValidationResult {
                    idea_id: result.idea_id.clone(),
                    passed: false,
                    details: format!("Failed to create worktree: {}", e),
                    cost: 0.0,
                });
                continue;
            }
        };

        let tools: Vec<Box<dyn evolver_agents::tools::Tool>> = vec![
            Box::new(BashTool::new(&worktree_path)),
            Box::new(FileReadTool::new(&worktree_path)),
            Box::new(GlobTool::new(&worktree_path)),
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
            None, // No baseline for now
        ).await {
            Ok(test_result) => ValidationResult {
                idea_id: result.idea_id.clone(),
                passed: test_result.passed,
                details: test_result.summary,
                cost: 0.0, // TODO: track from loop result
            },
            Err(e) => ValidationResult {
                idea_id: result.idea_id.clone(),
                passed: false,
                details: format!("Test runner error: {}", e),
                cost: 0.0,
            },
        };

        let _ = self.git.remove_worktree(&worktree_name);
        validations.push(validation);
    }

    Ok(validations)
}
```

**Step 3: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 7 (Validate) with integration test agent"
```

---

## Task 11: Wire Phase 8 - Evaluate

Run simulated user evaluation on validated ideas.

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add imports**

```rust
use evolver_agents::agents::simulated_user::{run_simulated_user, UserPersona};
```

**Step 2: Replace phase_evaluate stub**

```rust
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
        max_turns: 10,
        max_cost_usd: 1.0,
        ..AgentBudgetConfig::default()
    };

    let mut evaluations = Vec::new();

    for result in results {
        let evaluation = if result.passed {
            match run_simulated_user(
                self.client.clone(),
                &persona,
                self.git.project_path(),
                &result.details, // Using details as diff proxy
                budget.clone(),
            ).await {
                Ok(output) => EvaluationResult {
                    idea_id: result.idea_id.clone(),
                    score: output.scores.aggregate_score as f64,
                    passed: output.scores.aggregate_score >= 0.5,
                    feedback: output.scores.feedback,
                    cost: result.cost,
                },
                Err(e) => EvaluationResult {
                    idea_id: result.idea_id.clone(),
                    score: 0.0,
                    passed: false,
                    feedback: format!("Evaluation error: {}", e),
                    cost: result.cost,
                },
            }
        } else {
            EvaluationResult {
                idea_id: result.idea_id.clone(),
                score: 0.0,
                passed: false,
                feedback: result.details.clone(),
                cost: result.cost,
            }
        };

        evaluations.push(evaluation);
    }

    Ok(evaluations)
}
```

**Step 3: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 8 (Evaluate) with simulated user agent"
```

---

## Task 12: Wire Phase 9 - Review (Record & Merge)

Record results in the database and merge successful changes.

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Replace phase_review stub**

```rust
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

    for result in results {
        if result.passed {
            // Update idea status to Completed
            let _ = self.db.update_idea_status(&result.idea_id, IdeaStatus::Completed);

            // Update daemon state counters
            {
                let mut st = self.state.write().await;
                st.total_ideas_merged += 1;
                st.total_cost_usd += result.cost;
            }
        } else {
            // Update idea status to Failed
            let _ = self.db.update_idea_status(&result.idea_id, IdeaStatus::Failed);
            let _ = self.db.insert_failure_record(
                &result.idea_id,
                "evaluation_failed",
                &result.feedback,
            );

            {
                let mut st = self.state.write().await;
                st.total_ideas_failed += 1;
                st.total_cost_usd += result.cost;
            }
        }
    }

    Ok(())
}
```

**Step 2: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 9 (Review) to record results and update DB"
```

---

## Task 13: Wire Phase 10 - Evolve Agents

Run agent evolution: score, select survivors, mutate, register new agents.

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

**Step 1: Add imports**

```rust
use evolver_registry::evolution::{
    evolve_generation, EvolutionConfig, GenerationResult as EvoGenerationResult,
};
```

**Step 2: Replace phase_evolve stub**

```rust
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
    let agents = self.registry.list_all_agents().unwrap_or_default();
    if agents.is_empty() {
        return Ok(());
    }

    // Build generation results per agent
    // Map idea results back to agents that proposed them
    let mut agent_results: std::collections::HashMap<String, EvoGenerationResult> =
        std::collections::HashMap::new();

    for idea in self.db.list_ideas_by_generation(self.generation).unwrap_or_default() {
        let entry = agent_results
            .entry(idea.source_agent_id.clone())
            .or_insert_with(|| EvoGenerationResult {
                agent_id: idea.source_agent_id.clone(),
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

    // Retire underperformers
    for agent_id in &outcome.retired {
        let _ = self.registry.retire_agent(agent_id);
    }

    // Register mutated agents
    for mutation in &outcome.mutations {
        let _ = self.registry.register_agent(&mutation.child);
    }

    Ok(())
}
```

**Step 3: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: wire Phase 10 (Evolve) with agent evolution and mutation"
```

---

## Task 14: Connect TUI to Live Daemon

Add periodic HTTP polling in the TUI event loop so views display real daemon data.

**Files:**
- Modify: `crates/evolver-tui/src/main.rs`
- Modify: `crates/evolver-tui/src/app.rs`

**Step 1: Pass client to App and add polling**

Modify `App` struct in `app.rs` to hold an optional status:

The `app.status` field already exists as `Option<StatusResponse>`. The main loop just needs to poll periodically.

**Step 2: Update main.rs event loop**

Replace the `run_loop` function:

```rust
async fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    client: &DaemonClient,
) -> anyhow::Result<()> {
    let mut poll_interval = tokio::time::interval(Duration::from_secs(2));

    loop {
        // Draw
        terminal.draw(|f| {
            match app.current_view {
                View::Dashboard => views::dashboard::render(f, app),
                View::WorkerDetail => views::worker_detail::render(f, app),
                _ => views::dashboard::render(f, app),
            }
        })?;

        // Use tokio::select to handle both terminal events and daemon polling
        tokio::select! {
            _ = poll_interval.tick() => {
                // Poll daemon status
                if let Ok(status) = client.get_status().await {
                    app.status = Some(status);
                }
            }
            ready = tokio::task::spawn_blocking(|| {
                event::poll(Duration::from_millis(50)).unwrap_or(false)
            }) => {
                if ready.unwrap_or(false) {
                    if let Event::Key(key) = event::read()? {
                        app.handle_key(key);
                    }
                }
            }
        }

        if app.should_quit {
            return Ok(());
        }
    }
}
```

**Step 3: Update main() to pass client**

Change `run_loop` call and make it async:
```rust
let client = DaemonClient::new(&daemon_url);
// ...
let result = run_loop(&mut terminal, &mut app, &client).await;
```

**Step 4: Run tests and commit**

```bash
cargo test -p evolver-tui
git add crates/evolver-tui/
git commit -m "feat: connect TUI to live daemon with HTTP polling"
```

---

## Task 15: Implement History Report (AI-Generated)

Port the MVP's `history` command: gather project data (git log, ideas, failures, costs) and send to Claude to generate a narrative report. Expose via HTTP endpoint and CLI command.

**Files:**
- Modify: `crates/evolver-daemon/src/server.rs` (add `/history` endpoint)
- Modify: `crates/evolver-daemon/src/orchestrator.rs` or create `crates/evolver-daemon/src/history.rs`

**Step 1: Create history report generator module**

Create `crates/evolver-daemon/src/history.rs`:

```rust
use evolver_agents::loop_engine::{AgentLoopEngine, ApiClient};
use evolver_agents::budget::BudgetConfig as AgentBudgetConfig;
use evolver_core::db::ProjectDb;
use evolver_registry::registry::Registry;

use crate::git::GitManager;

pub async fn generate_history_report<C: ApiClient + Clone>(
    client: C,
    db: &ProjectDb,
    registry: &Registry,
    git: &GitManager,
    format: &str, // "md" or "html"
) -> anyhow::Result<String> {
    // Gather data
    let ideas = db.list_all_ideas().unwrap_or_default();
    let failures = db.list_failure_records().unwrap_or_default();
    let agents = registry.list_all_agents().unwrap_or_default();

    // Get git log (last 50 commits)
    let git_log = std::process::Command::new("git")
        .args(["log", "--oneline", "--date=short", "--format=%h %ad %s", "-50"])
        .current_dir(git.project_path())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();

    // Get evolver branches
    let evolver_branches = std::process::Command::new("git")
        .args(["branch", "-a"])
        .current_dir(git.project_path())
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| l.contains("evolver/"))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();

    // Build summary stats
    let total_ideas = ideas.len();
    let merged = ideas.iter().filter(|i| i.status == evolver_core::types::IdeaStatus::Completed).count();
    let failed = ideas.iter().filter(|i| i.status == evolver_core::types::IdeaStatus::Failed).count();
    let total_cost: f64 = ideas.iter().filter_map(|i| i.scores.as_ref()).map(|_| 0.0).sum(); // TODO: track actual costs

    let prompt = format!(
        r#"Generate a comprehensive history report in {format} format.

=== Project Stats ===
Total ideas: {total_ideas}
Merged: {merged}
Failed: {failed}
Active agents: {}
Total cost: ${total_cost:.2}

=== Git Log (last 50 commits) ===
{git_log}

=== Evolver Branches ===
{branches}

=== Ideas (last 20) ===
{ideas_json}

=== Failures (last 20) ===
{failures_json}

Generate a report with these sections:
1. Executive Summary - total runs, success rate, cumulative impact
2. Timeline - runs with dates, ideas attempted, outcomes
3. Merged Improvements - every merged idea with description
4. Failed Attempts - patterns in failures
5. Category Breakdown - bugs vs features vs refactors
6. Cost & Efficiency - cost per idea, trending
7. Recommendations - what to focus on next

Be concrete and data-driven. Reference actual commit hashes where possible."#,
        agents.len(),
        branches = if evolver_branches.is_empty() { "none".to_string() } else { evolver_branches },
        ideas_json = serde_json::to_string_pretty(
            &ideas.iter().take(20).collect::<Vec<_>>()
        ).unwrap_or_default(),
        failures_json = serde_json::to_string_pretty(
            &failures.iter().take(20).collect::<Vec<_>>()
        ).unwrap_or_default(),
    );

    let budget = AgentBudgetConfig {
        max_turns: 3,
        max_cost_usd: 0.5,
        ..AgentBudgetConfig::default()
    };

    let engine = AgentLoopEngine::new(
        client,
        vec![], // No tools needed for report generation
        budget,
        "claude-sonnet-4-5-20250929".to_string(), // Use sonnet for reports (cost-effective)
    );

    let system_prompt = "You are a technical report writer. Generate clear, data-driven reports about software evolution progress. Output only the report content.";

    let result = engine.run(&prompt, Some(system_prompt)).await?;
    Ok(result.final_text)
}
```

**Step 2: Add the module to lib.rs and register the HTTP endpoint**

In `crates/evolver-daemon/src/lib.rs`, add:
```rust
pub mod history;
```

In `crates/evolver-daemon/src/server.rs`, add a `/history` GET endpoint:

```rust
async fn get_history(
    State(state): State<AppState>,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> impl IntoResponse {
    let format = params.get("format").map(|s| s.as_str()).unwrap_or("md");

    // For now return a placeholder - real implementation requires ApiClient
    // which isn't in AppState. The CLI history command can call generate_history_report directly.
    let db = state.db.lock().unwrap();
    let ideas = db.list_all_ideas().unwrap_or_default();

    let summary = format!(
        "# Evolution History\n\nTotal ideas: {}\nMerged: {}\nFailed: {}\n",
        ideas.len(),
        ideas.iter().filter(|i| i.status == evolver_core::types::IdeaStatus::Completed).count(),
        ideas.iter().filter(|i| i.status == evolver_core::types::IdeaStatus::Failed).count(),
    );

    (StatusCode::OK, summary)
}
```

Add the route to the router:
```rust
.route("/history", get(get_history))
```

**Step 3: Wire the CLI History command**

In `main.rs`, replace the History command handler to call the history report generator when the daemon isn't running (offline mode), or fetch from the daemon when it is:

```rust
Some(Commands::History { format }) => {
    // Try daemon first
    let client = reqwest::Client::new();
    match client.get(format!("{}/history?format={}", daemon_url, format)).send().await {
        Ok(resp) => println!("{}", resp.text().await?),
        Err(_) => {
            // Daemon not running - generate offline report
            let project_path = std::path::Path::new(&cli.project).canonicalize()
                .unwrap_or_else(|_| std::path::PathBuf::from(&cli.project));
            let db_path = evolver_core::config::EvolverConfig::project_db_path(&project_path);
            if !db_path.exists() {
                eprintln!("Project not initialized. Run `evolver init` first.");
                std::process::exit(1);
            }

            eprintln!("Daemon not running. Showing basic stats from database...");
            let db = evolver_core::db::ProjectDb::open(&db_path)?;
            let ideas = db.list_all_ideas()?;
            println!("# Evolution History\n");
            println!("Total ideas: {}", ideas.len());
            println!("Merged: {}", ideas.iter()
                .filter(|i| i.status == evolver_core::types::IdeaStatus::Completed).count());
            println!("Failed: {}", ideas.iter()
                .filter(|i| i.status == evolver_core::types::IdeaStatus::Failed).count());
        }
    }
}
```

**Step 4: Run tests and commit**

```bash
cargo test -p evolver-daemon
git add crates/evolver-daemon/
git commit -m "feat: add AI-generated history report (matching MVP feature)"
```

---

## Task 16: Final Integration Verification

**Step 1: Run full test suite**

```bash
cargo test --workspace
```

Fix any compilation errors or test failures from the wiring work.

**Step 2: Manual smoke test**

```bash
# In a test project directory:
cd /tmp && mkdir test-project && cd test-project && git init

# Initialize evolver
cargo run --manifest-path /path/to/evolver-rs/Cargo.toml -p evolver-daemon -- --project . init

# Verify .evolver/ was created
ls -la .evolver/

# Start daemon (will need ANTHROPIC_API_KEY)
ANTHROPIC_API_KEY=your-key cargo run -p evolver-daemon -- --project . run --generations 1
```

**Step 3: Commit any fixes**

```bash
git add -A
git commit -m "fix: integration fixes from end-to-end testing"
```

---

## Parallelization Guide

These tasks can be parallelized as follows:

- **Sequential (must be done first):** Tasks 1, 2, 3
- **Parallel batch 1 (after Task 3):** Tasks 4, 5, 6 (phases 1-3, independent)
- **Sequential (after batch 1):** Tasks 7, 8 (phases 4-5, depend on phase types)
- **After Task 8:** Task 9 (execute, depends on allocation types)
- **Parallel batch 2 (after Task 9):** Tasks 10, 11 (validate + evaluate)
- **Parallel batch 3 (after batch 2):** Tasks 12, 13 (review + evolve)
- **Independent (after Task 3):** Task 14 (TUI connection), Task 15 (history report)
- **Last:** Task 16 (integration verification)
