# Pipeline Gaps Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Fix all 12 identified gaps in the wired pipeline, from critical (worker changes lost, validation tests wrong code, merge never happens) through polish (TUI data, port mismatch, missing endpoints).

**Architecture:** The core fix is switching from ephemeral diffs to persistent git branches. Workers commit to `evolver/idea-{short_id}` branches. Validators check out those branches. Reviewers `git merge` passing branches into main. Everything else flows from having real branch-based workflow.

**Tech Stack:** Rust, tokio, axum, ratatui, git2 (or git CLI)

---

## Prerequisites

- Working directory: `/Users/eranshir/Documents/Projects/auto/evolver-rs`
- `cargo test --workspace` passes (328 tests)
- All 10 orchestrator phases wired (commit `5c21bcb`)

---

## Gap 1 (Critical): Worker changes persist as git branches

Workers currently create a worktree, make changes, capture diff as string, then delete the worktree. The diff is never used again.

### Task 1: Update GitManager with branch-based worktree methods

**Files:**
- Modify: `crates/evolver-daemon/src/git.rs`

Add three new methods to `GitManager`:

```rust
/// Create a worktree on a new branch. The branch is created from HEAD.
/// Returns the worktree path.
pub fn create_worktree_branch(&self, branch_name: &str) -> anyhow::Result<PathBuf> {
    let worktree_path = self.worktree_dir.join(branch_name);
    let output = std::process::Command::new("git")
        .args(["worktree", "add", "-b", branch_name,
               &worktree_path.to_string_lossy()])
        .current_dir(&self.project_path)
        .output()?;
    if !output.status.success() {
        anyhow::bail!("git worktree add failed: {}",
            String::from_utf8_lossy(&output.stderr));
    }
    Ok(worktree_path)
}

/// Commit all changes in a worktree with the given message.
/// Returns the commit hash.
pub fn commit_worktree(&self, worktree_name: &str, message: &str) -> anyhow::Result<String> {
    let worktree_path = self.worktree_dir.join(worktree_name);
    // git add -A
    std::process::Command::new("git")
        .args(["add", "-A"])
        .current_dir(&worktree_path)
        .output()?;
    // git commit
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=evolver", "-c", "user.email=evolver@local",
               "commit", "-m", message, "--allow-empty"])
        .current_dir(&worktree_path)
        .output()?;
    if !output.status.success() {
        anyhow::bail!("git commit failed: {}",
            String::from_utf8_lossy(&output.stderr));
    }
    // Get commit hash
    let hash_output = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&worktree_path)
        .output()?;
    Ok(String::from_utf8_lossy(&hash_output.stdout).trim().to_string())
}

/// Merge a branch into the current branch (main).
/// Returns Ok if merge succeeded, Err if conflicts.
pub fn merge_branch(&self, branch_name: &str) -> anyhow::Result<()> {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=evolver", "-c", "user.email=evolver@local",
               "merge", "--no-ff", "-m",
               &format!("evolver: merge {}", branch_name), branch_name])
        .current_dir(&self.project_path)
        .output()?;
    if !output.status.success() {
        // Abort the failed merge
        let _ = std::process::Command::new("git")
            .args(["merge", "--abort"])
            .current_dir(&self.project_path)
            .output();
        anyhow::bail!("merge failed: {}",
            String::from_utf8_lossy(&output.stderr));
    }
    Ok(())
}

/// Delete a local branch.
pub fn delete_branch(&self, branch_name: &str) -> anyhow::Result<()> {
    std::process::Command::new("git")
        .args(["branch", "-D", branch_name])
        .current_dir(&self.project_path)
        .output()?;
    Ok(())
}
```

Add tests for each method using tempdir repos.

### Task 2: Update execute_single_idea to use branch workflow

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

Change `execute_single_idea` to:
1. Call `git.create_worktree_branch(&branch_name)` instead of `git.create_worktree()`
2. After the agent finishes, call `git.commit_worktree(&branch_name, &message)`
3. Get diff via `git.diff_worktree()` (for the WorkerResult)
4. Remove the worktree but **keep the branch**: `git.remove_worktree(&branch_name)`
5. Store `branch_name` in `WorkerResult`

Add `branch_name: String` field to `WorkerResult`.

### Task 3: Update phase_validate to test the actual branch

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

Change `phase_validate` to:
1. For each successful WorkerResult, create worktree from the **existing branch** (not a new branch)
   - Use `git worktree add <path> <branch>` (without `-b`) to check out the existing branch
2. Run integration tests in that worktree
3. Clean up the worktree (keep branch for merge)

Add `GitManager::checkout_worktree_branch(branch: &str)` method that does `git worktree add <path> <branch>` without creating a new branch.

### Task 4: Update phase_review to git merge passing branches

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

Change `phase_review` to:
1. For each `passed` result: call `git.merge_branch(&branch_name)`
   - If merge succeeds: mark as Merged in DB
   - If merge fails (conflict): mark as Failed, record failure reason
2. For each failed result: mark as Failed in DB
3. Clean up all branches (both passed and failed): `git.delete_branch()`

Store `branch_name` in `ValidationResult` and `EvaluationResult` (pass it through the chain).

---

## Gap 2 (Important): Track active workers in daemon state

### Task 5: Push workers into state.active_workers

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

In `phase_execute`:
1. Before spawning each worker, add an `ActiveWorker` to `state.active_workers`
2. After each worker completes, remove it from `state.active_workers`
3. Use the shared `Arc<RwLock<DaemonState>>` — pass it into `execute_single_idea`

---

## Gap 3 (Important): Fix cost tracking

### Task 6: Propagate costs through validation and evaluation

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

1. In `phase_validate`: capture `loop_result.token_usage.cost_usd` from `run_integration_test` result and store in `ValidationResult.cost`
2. In `phase_evaluate`: capture cost from `run_simulated_user` result and add to `EvaluationResult.cost`
3. Ensure `phase_review` sums all costs into `state.total_cost_usd`

---

## Gap 4 (Important): Feed discovery axes to research

### Task 7: Restructure phase 1-3 concurrency

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

Change from `tokio::join!(discover, research, mine_failures)` to:
1. Run `discover` and `mine_failures` concurrently: `tokio::join!(phase_discover, phase_mine_failures)`
2. Then run `phase_research(axes)` sequentially, passing the discovery axes

Update `phase_research` signature to accept `&[ImprovementAxis]` instead of using a placeholder.

---

## Gap 5 (Important): Pass actual diff to simulated user

### Task 8: Thread diff through validation to evaluation

**Files:**
- Modify: `crates/evolver-daemon/src/orchestrator.rs`

1. Add `diff: String` field to `ValidationResult`
2. In `phase_validate`, copy the diff from the corresponding `WorkerResult`
3. In `phase_evaluate`, pass `result.diff` (not `result.details`) to `run_simulated_user`

---

## Gap 6 (Polish): Fix port mismatch

### Task 9: Align TUI default port with daemon

**Files:**
- Modify: `crates/evolver-tui/src/main.rs`

Change `DEFAULT_DAEMON_URL` from `http://127.0.0.1:3000` to `http://127.0.0.1:3742`.

---

## Gap 7 (Polish): Wire `evolver tui` CLI command

### Task 10: Launch TUI from daemon CLI

**Files:**
- Modify: `crates/evolver-daemon/src/main.rs`

Replace the `Tui` stub with code that either:
- Calls `evolver_tui::run(daemon_url)` if we make the TUI a library, OR
- Spawns the `evolver-tui` binary as a child process with the daemon URL as arg

Simplest: make evolver-tui expose a `pub async fn run(url: &str)` in its lib.rs, then call it from the daemon.

---

## Gap 8 (Polish): Add missing server endpoints

### Task 11: Add /registry/search and /registry/lineage endpoints

**Files:**
- Modify: `crates/evolver-daemon/src/server.rs`

Add:
- `GET /registry/search?q=<query>` - search agents by name/description
- `GET /registry/lineage/{id}` - return agent lineage (parent chain)

These need corresponding methods on `Registry`. If not present, add `search_agents(&str)` and `get_agent_lineage(&AgentId)` to `evolver_registry`.

---

## Gap 9 (Polish): TUI fetches real data for all views

### Task 12: Add data fetching for Ideas, History, Failures, Registry views

**Files:**
- Modify: `crates/evolver-tui/src/client.rs` (add methods)
- Modify: `crates/evolver-tui/src/app.rs` (add fields for cached data)
- Modify: `crates/evolver-tui/src/main.rs` (poll more endpoints)
- Modify: `crates/evolver-tui/src/views/*.rs` (render real data)

Add `DaemonClient` methods: `get_ideas()`, `get_history()`, `get_agents()`.
Add `App` fields: `ideas: Vec<Idea>`, `history_text: String`, `agents: Vec<Agent>`.
In `run_loop`, poll different endpoints based on current view.
Update each view to render from `App` data instead of placeholders.

---

## Gap 10 (Polish): TUI command dispatch

### Task 13: Wire r/p/s keys and :command bar to daemon HTTP

**Files:**
- Modify: `crates/evolver-tui/src/app.rs`
- Modify: `crates/evolver-tui/src/main.rs`

Make `handle_key` return an `Option<Command>` enum instead of calling the daemon directly (App has no async). In `run_loop`, match on the returned command and dispatch HTTP calls via `DaemonClient`.

Commands: `Run`, `Pause`, `Stop`, `Merge(id)`, `Focus(id)`.

---

## Parallelization Guide

- **Batch 1 (Critical — sequential):** Tasks 1 → 2 → 3 → 4 (branch workflow, must be sequential)
- **Batch 2 (Important — parallel after batch 1):** Tasks 5, 6, 7, 8 (all independent orchestrator fixes)
- **Batch 3 (Polish — parallel after batch 2):** Tasks 9, 10, 11, 12, 13 (all independent)
