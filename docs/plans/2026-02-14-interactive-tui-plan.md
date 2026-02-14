# Interactive TUI Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Transform the evolver TUI from a passive viewer into an optional control surface where users can prioritize/add/retry ideas, steer improvement axes, and approve/reject merges.

**Architecture:** New REST endpoints on the daemon accept user actions. The TUI sends HTTP commands via DaemonClient. Pipeline phases read updated state (priorities, steering weights, merge mode) at the start of each generation. No new background threads — just REST writes + DB reads.

**Tech Stack:** Rust, axum (HTTP), rusqlite (DB migrations), ratatui + crossterm (TUI), reqwest (TUI client), serde_json.

---

## Task 1: DB Migration — New Columns and Steering Table

Add `user_priority` and `source` columns to `ideas`, reshape the `steering` table to support per-axis weights and merge mode, and add the `MergePending` idea status.

**Files:**
- Modify: `crates/evolver-core/src/db.rs` (migrations, new methods)
- Modify: `crates/evolver-core/src/types.rs` (IdeaStatus::MergePending, new structs)
- Modify: `crates/evolver-core/src/config.rs` (MergeMode in config)

**Step 1: Add `MergePending` to `IdeaStatus` and add steering types**

In `crates/evolver-core/src/types.rs`, add `MergePending` variant and new types:

```rust
// In IdeaStatus enum, add:
    MergePending,

// In can_transition_to, add:
    | (IdeaStatus::Evaluating, IdeaStatus::MergePending)
    | (IdeaStatus::MergePending, IdeaStatus::Merged)
    | (IdeaStatus::MergePending, IdeaStatus::Failed)
    | (IdeaStatus::Failed, IdeaStatus::Queued)  // retry

// Add new types:
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeMode {
    Auto,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteeringAxis {
    pub axis: String,
    pub weight: u32,
    pub updated_at: String,
}
```

**Step 2: Add `user_priority` and `source` to `Idea` struct**

In `crates/evolver-core/src/types.rs`, add fields to the `Idea` struct:

```rust
pub struct Idea {
    // ... existing fields ...
    #[serde(default)]
    pub user_priority: i32,       // -2 to +2, default 0; -99 = deleted
    #[serde(default = "default_source")]
    pub source: String,           // "agent" or "user"
}

fn default_source() -> String { "agent".to_string() }
```

**Step 3: Write the DB migration**

In `crates/evolver-core/src/db.rs`, add a second migration to `migrations()`:

```rust
M::up(
    "ALTER TABLE ideas ADD COLUMN user_priority INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE ideas ADD COLUMN source TEXT NOT NULL DEFAULT 'agent';

     DROP TABLE IF EXISTS steering;
     CREATE TABLE steering (
         axis TEXT PRIMARY KEY,
         weight INTEGER NOT NULL DEFAULT 5,
         updated_at TEXT NOT NULL
     );
     INSERT INTO steering (axis, weight, updated_at) VALUES ('_merge_mode', 0, datetime('now'));
    "
),
```

Note: `_merge_mode` uses weight=0 for Auto, weight=1 for Manual.

**Step 4: Update `insert_idea` and `row_to_idea` to include new columns**

In `crates/evolver-core/src/db.rs`:

- `insert_idea`: add `user_priority` and `source` to INSERT statement (params 14, 15)
- `row_to_idea`: read columns 13 (`user_priority`) and 14 (`source`) after `created_at`
- Update all SELECT queries to include the two new columns

**Step 5: Add new DB methods**

In `crates/evolver-core/src/db.rs`:

```rust
pub fn update_idea_priority(&self, id: &IdeaId, priority: i32) -> DbResult<()> {
    self.conn.execute(
        "UPDATE ideas SET user_priority = ?1 WHERE id = ?2",
        params![priority, id.as_str()],
    )?;
    Ok(())
}

pub fn get_steering_axes(&self) -> DbResult<Vec<SteeringAxis>> {
    let mut stmt = self.conn.prepare(
        "SELECT axis, weight, updated_at FROM steering WHERE axis NOT LIKE '\\_%' ESCAPE '\\' ORDER BY axis"
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(SteeringAxis {
            axis: row.get(0)?,
            weight: row.get(1)?,
            updated_at: row.get(2)?,
        })
    })?;
    let mut axes = Vec::new();
    for row in rows { axes.push(row?); }
    Ok(axes)
}

pub fn set_steering_weight(&self, axis: &str, weight: u32) -> DbResult<()> {
    self.conn.execute(
        "INSERT INTO steering (axis, weight, updated_at) VALUES (?1, ?2, datetime('now'))
         ON CONFLICT(axis) DO UPDATE SET weight = ?2, updated_at = datetime('now')",
        params![axis, weight],
    )?;
    Ok(())
}

pub fn get_merge_mode(&self) -> DbResult<MergeMode> {
    let weight: u32 = self.conn.query_row(
        "SELECT weight FROM steering WHERE axis = '_merge_mode'",
        [],
        |row| row.get(0),
    ).unwrap_or(0);
    Ok(if weight == 1 { MergeMode::Manual } else { MergeMode::Auto })
}

pub fn set_merge_mode(&self, mode: MergeMode) -> DbResult<()> {
    let weight = match mode { MergeMode::Auto => 0, MergeMode::Manual => 1 };
    self.set_steering_weight("_merge_mode", weight)
}

pub fn seed_steering_axes(&self, axes: &[String]) -> DbResult<()> {
    for axis in axes {
        self.conn.execute(
            "INSERT OR IGNORE INTO steering (axis, weight, updated_at) VALUES (?1, 5, datetime('now'))",
            params![axis],
        )?;
    }
    Ok(())
}
```

**Step 6: Write tests**

```rust
#[test]
fn test_update_idea_priority() {
    let db = test_db();
    let idea = make_test_idea();
    db.insert_idea(&idea).unwrap();
    db.update_idea_priority(&idea.id, 2).unwrap();
    let fetched = db.get_idea(&idea.id).unwrap().unwrap();
    assert_eq!(fetched.user_priority, 2);
}

#[test]
fn test_steering_crud() {
    let db = test_db();
    db.set_steering_weight("security", 8).unwrap();
    db.set_steering_weight("testing", 3).unwrap();
    let axes = db.get_steering_axes().unwrap();
    assert_eq!(axes.len(), 2);
    assert_eq!(axes[0].axis, "security");
    assert_eq!(axes[0].weight, 8);
}

#[test]
fn test_merge_mode_default_auto() {
    let db = test_db();
    assert_eq!(db.get_merge_mode().unwrap(), MergeMode::Auto);
}

#[test]
fn test_merge_mode_toggle() {
    let db = test_db();
    db.set_merge_mode(MergeMode::Manual).unwrap();
    assert_eq!(db.get_merge_mode().unwrap(), MergeMode::Manual);
    db.set_merge_mode(MergeMode::Auto).unwrap();
    assert_eq!(db.get_merge_mode().unwrap(), MergeMode::Auto);
}

#[test]
fn test_idea_status_merge_pending_transitions() {
    assert!(IdeaStatus::Evaluating.can_transition_to(&IdeaStatus::MergePending));
    assert!(IdeaStatus::MergePending.can_transition_to(&IdeaStatus::Merged));
    assert!(IdeaStatus::MergePending.can_transition_to(&IdeaStatus::Failed));
    assert!(IdeaStatus::Failed.can_transition_to(&IdeaStatus::Queued)); // retry
}
```

**Step 7: Run tests**

Run: `cargo test -p evolver-core`
Expected: All existing + new tests pass.

**Step 8: Commit**

```bash
git add crates/evolver-core/src/db.rs crates/evolver-core/src/types.rs
git commit -m "feat: add user_priority, source columns, steering table, MergePending status"
```

---

## Task 2: Server Endpoints — Idea Curation

Add REST endpoints for setting idea priority, adding user ideas, and retrying failed ideas.

**Files:**
- Modify: `crates/evolver-daemon/src/server.rs` (new routes + handlers)

**Step 1: Add request types and routes**

```rust
// New request types
#[derive(Deserialize)]
struct PriorityRequest {
    priority: i32,
}

#[derive(Deserialize)]
struct AddIdeaRequest {
    title: String,
    description: String,
}
```

Add to `router()`:

```rust
.route("/ideas/{id}/priority", post(handle_set_priority))
.route("/ideas", post(handle_add_idea))
.route("/ideas/{id}/retry", post(handle_retry_idea))
```

**Step 2: Implement handlers**

```rust
async fn handle_set_priority(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PriorityRequest>,
) -> Result<Json<CommandResponse>, StatusCode> {
    let idea_id: IdeaId = serde_json::from_str(&format!("\"{id}\""))
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.update_idea_priority(&idea_id, body.priority)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CommandResponse { ok: true, message: format!("Priority set to {}", body.priority) }))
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
    let idea_id: IdeaId = serde_json::from_str(&format!("\"{id}\""))
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.update_idea_status(&idea_id, IdeaStatus::Queued)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CommandResponse { ok: true, message: "Idea re-queued for retry".to_string() }))
}
```

**Step 3: Write tests**

```rust
#[tokio::test]
async fn test_post_set_priority() {
    let app_state = test_app_state();
    // Insert an idea first
    let idea_id = {
        let db = app_state.db.lock().unwrap();
        let idea = make_test_idea(); // helper
        db.insert_idea(&idea).unwrap();
        idea.id.as_str()
    };
    let app = router(app_state);
    let resp = app.oneshot(
        Request::post(&format!("/ideas/{idea_id}/priority"))
            .header("content-type", "application/json")
            .body(Body::from(r#"{"priority": 2}"#))
            .unwrap(),
    ).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_post_add_idea() {
    let app = router(test_app_state());
    let resp = app.oneshot(
        Request::post("/ideas")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"title":"My idea","description":"Do something"}"#))
            .unwrap(),
    ).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let idea: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(idea["title"], "My idea");
    assert_eq!(idea["source"], "user");
    assert_eq!(idea["user_priority"], 1);
}

#[tokio::test]
async fn test_post_retry_idea() {
    let app_state = test_app_state();
    let idea_id = {
        let db = app_state.db.lock().unwrap();
        let mut idea = make_test_idea();
        idea.status = IdeaStatus::Failed;
        db.insert_idea(&idea).unwrap();
        idea.id.as_str()
    };
    let app = router(app_state);
    let resp = app.oneshot(
        Request::post(&format!("/ideas/{idea_id}/retry"))
            .body(Body::empty())
            .unwrap(),
    ).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}
```

**Step 4: Run tests**

Run: `cargo test -p evolver-daemon -- server`
Expected: All pass.

**Step 5: Commit**

```bash
git add crates/evolver-daemon/src/server.rs
git commit -m "feat: add idea curation endpoints (priority, add, retry)"
```

---

## Task 3: Server Endpoints — Steering and Merge Control

Add REST endpoints for steering axes and merge mode.

**Files:**
- Modify: `crates/evolver-daemon/src/server.rs` (new routes + handlers)

**Step 1: Add routes**

```rust
.route("/steering", get(handle_get_steering).put(handle_set_steering))
.route("/merge-mode", get(handle_get_merge_mode).put(handle_set_merge_mode))
.route("/merge-queue/{id}/approve", post(handle_approve_merge))
.route("/merge-queue/{id}/reject", post(handle_reject_merge))
```

**Step 2: Add request types and handlers**

```rust
#[derive(Deserialize)]
struct SetSteeringRequest {
    axis: String,
    weight: u32,
}

#[derive(Deserialize)]
struct SetMergeModeRequest {
    mode: String, // "auto" or "manual"
}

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
    Ok(Json(CommandResponse { ok: true, message: format!("Set {} to {}", body.axis, body.weight) }))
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
    Ok(Json(CommandResponse { ok: true, message: format!("Merge mode set to {}", body.mode) }))
}

async fn handle_approve_merge(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CommandResponse>, StatusCode> {
    let idea_id: IdeaId = serde_json::from_str(&format!("\"{id}\""))
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    // The orchestrator will pick up MergePending -> Merged on next review
    db.update_idea_status(&idea_id, IdeaStatus::Merged)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CommandResponse { ok: true, message: "Merge approved".to_string() }))
}

async fn handle_reject_merge(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CommandResponse>, StatusCode> {
    let idea_id: IdeaId = serde_json::from_str(&format!("\"{id}\""))
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let db = state.db.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.update_idea_status(&idea_id, IdeaStatus::Failed)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    db.insert_failure_record(&idea_id, "user_rejected", "Rejected by user in merge review")
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CommandResponse { ok: true, message: "Merge rejected".to_string() }))
}
```

**Step 3: Write tests**

```rust
#[tokio::test]
async fn test_steering_get_empty() {
    let app = router(test_app_state());
    let resp = app.oneshot(Request::get("/steering").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let axes: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert!(axes.is_empty()); // no axes seeded yet
}

#[tokio::test]
async fn test_steering_set_and_get() {
    let app_state = test_app_state();
    let app = router(app_state.clone());
    // Set
    let resp = app.oneshot(
        Request::put("/steering")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"axis":"security","weight":8}"#))
            .unwrap(),
    ).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    // Get (need fresh router since oneshot consumes it)
    let app2 = router(app_state);
    let resp = app2.oneshot(Request::get("/steering").body(Body::empty()).unwrap()).await.unwrap();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let axes: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(axes.len(), 1);
    assert_eq!(axes[0]["axis"], "security");
}

#[tokio::test]
async fn test_merge_mode_default_auto() {
    let app = router(test_app_state());
    let resp = app.oneshot(Request::get("/merge-mode").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let mode: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(mode["mode"], "Auto");
}
```

**Step 4: Run tests**

Run: `cargo test -p evolver-daemon -- server`
Expected: All pass.

**Step 5: Commit**

```bash
git add crates/evolver-daemon/src/server.rs
git commit -m "feat: add steering and merge control endpoints"
```

---

## Task 4: Pipeline Integration — Allocator Priorities and Review Merge Mode

Wire `user_priority` into the allocator's scoring and merge mode into the review phase.

**Files:**
- Modify: `crates/evolver-agents/src/agents/allocator.rs` (priority_score uses user_priority)
- Modify: `crates/evolver-daemon/src/orchestrator.rs` (review reads merge mode, seed steering)
- Modify: `crates/evolver-core/src/types.rs` (add user_priority to Idea if not already)

**Step 1: Update allocator `priority_score` to factor in `user_priority`**

In `crates/evolver-agents/src/agents/allocator.rs`, modify `priority_score`:

```rust
fn priority_score(&self, idea: &Idea, pool: &Pool) -> f32 {
    let mut score: f32 = 0.5;

    // Existing complexity scoring...
    match idea.complexity { /* ... existing ... */ }

    // Factor in user priority: each +1 adds 0.25, each -1 subtracts 0.25
    score += idea.user_priority as f32 * 0.25;

    // Deleted ideas (priority -99) get score 0
    if idea.user_priority <= -10 {
        return 0.0;
    }

    score.clamp(0.0, 1.0)
}
```

Also filter out deleted ideas in `allocate()` before classification:

```rust
pub fn allocate(&self, ideas: Vec<Idea>, ...) -> AllocationResult {
    // Filter out user-deleted ideas
    let ideas: Vec<Idea> = ideas.into_iter()
        .filter(|i| i.user_priority > -10)
        .collect();
    if ideas.is_empty() { /* ... */ }
    // ... rest unchanged
}
```

**Step 2: Update `phase_review` to respect merge mode**

In `crates/evolver-daemon/src/orchestrator.rs`, modify `phase_review`:

```rust
async fn phase_review(&self, results: &[EvaluationResult]) -> Result<(), OrchestratorError> {
    // ... existing setup ...

    // Check merge mode
    let merge_mode = {
        let db_guard = self.db.lock().map_err(|e| OrchestratorError::Internal(format!("lock: {e}")))?;
        db_guard.get_merge_mode().unwrap_or(MergeMode::Auto)
    };

    let mut outcomes = Vec::with_capacity(results.len());
    for result in results {
        if result.passed && !result.branch_name.is_empty() {
            match merge_mode {
                MergeMode::Auto => {
                    // Existing merge logic
                    match self.git.merge_branch(&result.branch_name) { /* ... */ }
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
        }
        // ... rest of cases ...

        // Only delete branch if not merge-pending
        if !result.branch_name.is_empty() && !outcome_is_pending {
            let _ = self.git.delete_branch(&result.branch_name);
        }
    }

    // Update DB: MergePending instead of Merged when in manual mode
    // ...
}
```

**Step 3: Seed steering axes after discovery phase**

In `phase_discover`, after discovering axes, seed them:

```rust
// After discovery completes and axes are available:
{
    let db_guard = self.db.lock().map_err(|e| /* ... */)?;
    let axis_names: Vec<String> = axes.iter().map(|a| a.name.clone()).collect();
    let _ = db_guard.seed_steering_axes(&axis_names);
}
```

**Step 4: Pass steering weights to ideation prompt**

In `phase_ideate`, read steering weights and include them in ideation context:

```rust
let steering = {
    let db_guard = self.db.lock().map_err(|e| /* ... */)?;
    db_guard.get_steering_axes().unwrap_or_default()
};
// Format as string and include in IdeationContext
let steering_text = steering.iter()
    .map(|a| format!("{}: {}/10", a.axis, a.weight))
    .collect::<Vec<_>>()
    .join(", ");
```

**Step 5: Write tests**

```rust
#[test]
fn test_priority_score_includes_user_priority() {
    let controller = AllocationController::new(AllocationConfig::default());
    let mut idea = make_test_idea();
    idea.user_priority = 2;
    let score_boosted = controller.priority_score(&idea, &Pool::Exploit);
    idea.user_priority = 0;
    let score_normal = controller.priority_score(&idea, &Pool::Exploit);
    assert!(score_boosted > score_normal);
}

#[test]
fn test_deleted_ideas_filtered_from_allocation() {
    let controller = AllocationController::new(AllocationConfig::default());
    let mut ideas = vec![make_test_idea(), make_test_idea()];
    ideas[0].user_priority = -99; // deleted
    let result = controller.allocate(ideas, &[], &[], &[]);
    // Deleted idea should not appear in selected
    for selected in &result.selected {
        assert!(selected.user_priority > -10);
    }
}
```

**Step 6: Run tests**

Run: `cargo test --all`
Expected: All pass.

**Step 7: Commit**

```bash
git add crates/evolver-agents/src/agents/allocator.rs crates/evolver-daemon/src/orchestrator.rs
git commit -m "feat: integrate user_priority in allocator and merge mode in review phase"
```

---

## Task 5: TUI Client — New Methods

Add methods to `DaemonClient` for all new endpoints.

**Files:**
- Modify: `crates/evolver-tui/src/client.rs`

**Step 1: Add new client methods**

```rust
/// Set an idea's user priority (-2 to +2, or -99 to delete).
pub async fn set_idea_priority(&self, id: &str, priority: i32) -> Result<()> {
    let url = format!("{}/ideas/{}/priority", self.base_url, id);
    self.client.post(&url)
        .json(&serde_json::json!({"priority": priority}))
        .send().await?
        .error_for_status()?;
    Ok(())
}

/// Add a user-submitted idea.
pub async fn add_idea(&self, title: &str, description: &str) -> Result<serde_json::Value> {
    let url = format!("{}/ideas", self.base_url);
    let resp = self.client.post(&url)
        .json(&serde_json::json!({"title": title, "description": description}))
        .send().await?
        .json::<serde_json::Value>().await?;
    Ok(resp)
}

/// Retry a failed idea (re-queues it).
pub async fn retry_idea(&self, id: &str) -> Result<()> {
    let url = format!("{}/ideas/{}/retry", self.base_url, id);
    self.client.post(&url).send().await?.error_for_status()?;
    Ok(())
}

/// Get steering axes and their weights.
pub async fn get_steering(&self) -> Result<Vec<serde_json::Value>> {
    let url = format!("{}/steering", self.base_url);
    let resp = self.client.get(&url).send().await?
        .json::<Vec<serde_json::Value>>().await?;
    Ok(resp)
}

/// Set weight for a steering axis.
pub async fn set_axis_weight(&self, axis: &str, weight: u32) -> Result<()> {
    let url = format!("{}/steering", self.base_url);
    self.client.put(&url)
        .json(&serde_json::json!({"axis": axis, "weight": weight}))
        .send().await?
        .error_for_status()?;
    Ok(())
}

/// Get current merge mode.
pub async fn get_merge_mode(&self) -> Result<String> {
    let url = format!("{}/merge-mode", self.base_url);
    let resp = self.client.get(&url).send().await?
        .json::<serde_json::Value>().await?;
    Ok(resp["mode"].as_str().unwrap_or("Auto").to_string())
}

/// Set merge mode ("auto" or "manual").
pub async fn set_merge_mode(&self, mode: &str) -> Result<()> {
    let url = format!("{}/merge-mode", self.base_url);
    self.client.put(&url)
        .json(&serde_json::json!({"mode": mode}))
        .send().await?
        .error_for_status()?;
    Ok(())
}

/// Approve a merge-pending idea.
pub async fn approve_merge(&self, id: &str) -> Result<()> {
    let url = format!("{}/merge-queue/{}/approve", self.base_url, id);
    self.client.post(&url).send().await?.error_for_status()?;
    Ok(())
}

/// Reject a merge-pending idea.
pub async fn reject_merge(&self, id: &str) -> Result<()> {
    let url = format!("{}/merge-queue/{}/reject", self.base_url, id);
    self.client.post(&url).send().await?.error_for_status()?;
    Ok(())
}
```

**Step 2: Run tests**

Run: `cargo test -p evolver-tui`
Expected: Compiles, existing tests pass.

**Step 3: Commit**

```bash
git add crates/evolver-tui/src/client.rs
git commit -m "feat: add TUI client methods for curation, steering, and merge control"
```

---

## Task 6: TUI App State — Input Mode and Action Keys

Add input mode, action dispatching, and new state fields to the App struct.

**Files:**
- Modify: `crates/evolver-tui/src/app.rs`

**Step 1: Add InputMode and new App fields**

```rust
/// State for inline text input (e.g., adding an idea).
#[derive(Debug, Clone)]
pub struct InputState {
    pub prompt: String,      // e.g., "Idea title: "
    pub buffer: String,      // current text
    pub cursor: usize,       // cursor position
    pub field_index: usize,  // which field (0=title, 1=description)
    pub fields: Vec<String>, // collected values
}

/// Actions the TUI can dispatch to the daemon.
#[derive(Debug, Clone)]
pub enum UserAction {
    SetPriority { idea_id: String, priority: i32 },
    DeleteIdea { idea_id: String },
    AddIdea { title: String, description: String },
    RetryIdea { idea_id: String },
    SetAxisWeight { axis: String, weight: u32 },
    ToggleMergeMode,
    ApproveMerge { idea_id: String },
    RejectMerge { idea_id: String },
}
```

Add to `App`:

```rust
pub struct App {
    // ... existing fields ...
    pub input_mode: Option<InputState>,
    pub steering: Vec<serde_json::Value>,
    pub merge_mode: String,
    pub pending_actions: Vec<UserAction>,
}
```

**Step 2: Add input mode key handling**

In `handle_key_event`, add input mode handling BEFORE command mode and normal mode:

```rust
// Input mode: text entry
if let Some(ref mut input) = self.input_mode {
    match key.code {
        KeyCode::Esc => { self.input_mode = None; return None; }
        KeyCode::Enter => {
            input.fields.push(input.buffer.clone());
            input.buffer.clear();
            input.cursor = 0;
            input.field_index += 1;
            if input.field_index == 1 {
                input.prompt = "Description: ".to_string();
            } else {
                // All fields collected — dispatch action
                let title = input.fields[0].clone();
                let desc = input.fields.get(1).cloned().unwrap_or_default();
                self.input_mode = None;
                self.pending_actions.push(UserAction::AddIdea { title, description: desc });
            }
            return None;
        }
        KeyCode::Backspace => {
            if input.cursor > 0 {
                input.cursor -= 1;
                input.buffer.remove(input.cursor);
            }
            return None;
        }
        KeyCode::Char(c) => {
            input.buffer.insert(input.cursor, c);
            input.cursor += 1;
            return None;
        }
        _ => { return None; }
    }
}
```

**Step 3: Add context-sensitive action keys in normal mode**

```rust
// In normal mode key handling, add view-specific actions:
KeyCode::Char('+') if self.current_view == View::Ideas => {
    if let Some(id) = self.selected_idea_id() {
        self.pending_actions.push(UserAction::SetPriority { idea_id: id, priority: self.current_idea_priority() + 1 });
    }
}
KeyCode::Char('-') if self.current_view == View::Ideas => {
    if let Some(id) = self.selected_idea_id() {
        self.pending_actions.push(UserAction::SetPriority { idea_id: id, priority: self.current_idea_priority() - 1 });
    }
}
KeyCode::Char('d') if self.current_view == View::Ideas => {
    if let Some(id) = self.selected_idea_id() {
        self.pending_actions.push(UserAction::DeleteIdea { idea_id: id });
    }
}
KeyCode::Char('a') if self.current_view == View::Ideas => {
    self.input_mode = Some(InputState {
        prompt: "Idea title: ".to_string(),
        buffer: String::new(),
        cursor: 0,
        field_index: 0,
        fields: Vec::new(),
    });
}
KeyCode::Char('R') if self.current_view == View::Ideas => {
    if let Some(id) = self.selected_idea_id() {
        self.pending_actions.push(UserAction::RetryIdea { idea_id: id });
    }
}
KeyCode::Char('y') if self.current_view == View::MergeQueue => {
    if let Some(id) = self.selected_idea_id() {
        self.pending_actions.push(UserAction::ApproveMerge { idea_id: id });
    }
}
KeyCode::Char('n') if self.current_view == View::MergeQueue => {
    if let Some(id) = self.selected_idea_id() {
        self.pending_actions.push(UserAction::RejectMerge { idea_id: id });
    }
}
KeyCode::Char('m') if self.current_view == View::MergeQueue => {
    self.pending_actions.push(UserAction::ToggleMergeMode);
}
```

**Step 4: Add helper methods**

```rust
/// Get the ID of the currently selected idea (based on view and scroll offset).
fn selected_idea_id(&self) -> Option<String> {
    let idx = self.scroll_offset();
    self.ideas.get(idx)
        .and_then(|v| v.get("id"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Get current priority of the selected idea.
fn current_idea_priority(&self) -> i32 {
    let idx = self.scroll_offset();
    self.ideas.get(idx)
        .and_then(|v| v.get("user_priority"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0) as i32
}

/// Drain pending actions (called by the main loop to dispatch to daemon).
pub fn drain_actions(&mut self) -> Vec<UserAction> {
    std::mem::take(&mut self.pending_actions)
}
```

**Step 5: Write tests**

```rust
#[test]
fn test_input_mode_esc_cancels() {
    let mut app = App::new();
    app.input_mode = Some(InputState {
        prompt: "Title: ".to_string(),
        buffer: "test".to_string(),
        cursor: 4,
        field_index: 0,
        fields: vec![],
    });
    app.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(app.input_mode.is_none());
}

#[test]
fn test_input_mode_typing() {
    let mut app = App::new();
    app.input_mode = Some(InputState {
        prompt: "Title: ".to_string(),
        buffer: String::new(),
        cursor: 0,
        field_index: 0,
        fields: vec![],
    });
    app.handle_key_event(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
    app.handle_key_event(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
    assert_eq!(app.input_mode.as_ref().unwrap().buffer, "hi");
}

#[test]
fn test_add_idea_action_dispatched() {
    let mut app = App::new();
    app.switch_view(View::Ideas);
    // Press 'a' to enter input mode
    app.handle_key_event(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
    assert!(app.input_mode.is_some());
    // Type title
    for c in "My idea".chars() {
        app.handle_key_event(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    app.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    // Type description
    for c in "Details".chars() {
        app.handle_key_event(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    app.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    // Should have dispatched action
    assert!(app.input_mode.is_none());
    let actions = app.drain_actions();
    assert_eq!(actions.len(), 1);
    assert!(matches!(&actions[0], UserAction::AddIdea { title, .. } if title == "My idea"));
}

#[test]
fn test_priority_keys_only_on_ideas_view() {
    let mut app = App::new();
    app.switch_view(View::Dashboard);
    app.handle_key_event(KeyEvent::new(KeyCode::Char('+'), KeyModifiers::NONE));
    assert!(app.drain_actions().is_empty()); // no action on dashboard
}
```

**Step 6: Run tests**

Run: `cargo test -p evolver-tui`
Expected: All pass.

**Step 7: Commit**

```bash
git add crates/evolver-tui/src/app.rs
git commit -m "feat: add TUI input mode, action dispatching, and context-sensitive keys"
```

---

## Task 7: TUI Main Loop — Dispatch Actions to Daemon

Wire the action queue from the App into actual HTTP calls in the TUI main loop.

**Files:**
- Modify: `crates/evolver-tui/src/main.rs` (main event loop dispatches actions)

**Step 1: Read current main.rs to understand the event loop**

Check `crates/evolver-tui/src/main.rs` for the event loop structure.

**Step 2: Add action dispatch after key handling**

After processing key events, drain actions and dispatch them:

```rust
// After handling key events in the main loop:
let actions = app.drain_actions();
for action in actions {
    match action {
        UserAction::SetPriority { idea_id, priority } => {
            let client = client.clone();
            tokio::spawn(async move {
                let _ = client.set_idea_priority(&idea_id, priority).await;
            });
        }
        UserAction::DeleteIdea { idea_id } => {
            let client = client.clone();
            tokio::spawn(async move {
                let _ = client.set_idea_priority(&idea_id, -99).await;
            });
        }
        UserAction::AddIdea { title, description } => {
            let client = client.clone();
            tokio::spawn(async move {
                let _ = client.add_idea(&title, &description).await;
            });
        }
        UserAction::RetryIdea { idea_id } => {
            let client = client.clone();
            tokio::spawn(async move {
                let _ = client.retry_idea(&idea_id).await;
            });
        }
        UserAction::SetAxisWeight { axis, weight } => {
            let client = client.clone();
            tokio::spawn(async move {
                let _ = client.set_axis_weight(&axis, weight).await;
            });
        }
        UserAction::ToggleMergeMode => {
            let new_mode = if app.merge_mode == "Auto" { "manual" } else { "auto" };
            let client = client.clone();
            let mode = new_mode.to_string();
            tokio::spawn(async move {
                let _ = client.set_merge_mode(&mode).await;
            });
        }
        UserAction::ApproveMerge { idea_id } => {
            let client = client.clone();
            tokio::spawn(async move {
                let _ = client.approve_merge(&idea_id).await;
            });
        }
        UserAction::RejectMerge { idea_id } => {
            let client = client.clone();
            tokio::spawn(async move {
                let _ = client.reject_merge(&idea_id).await;
            });
        }
    }
}
```

**Step 3: Add polling for steering and merge mode**

In the periodic poll tick (where status/ideas are fetched), add:

```rust
if let Ok(steering) = client.get_steering().await {
    app.steering = steering;
}
if let Ok(mode) = client.get_merge_mode().await {
    app.merge_mode = mode;
}
```

**Step 4: Run `cargo build -p evolver-tui`**

Expected: Compiles without errors.

**Step 5: Commit**

```bash
git add crates/evolver-tui/src/main.rs
git commit -m "feat: wire TUI action dispatch and polling for steering/merge mode"
```

---

## Task 8: TUI Views — Update Ideas, Merge Queue, and Input Bar

Update view rendering to show priorities, input bar, merge controls, and steering.

**Files:**
- Modify: `crates/evolver-tui/src/views/ideas.rs` (show priority, action hints)
- Modify: `crates/evolver-tui/src/views/merge_queue.rs` (show pending merges, y/n controls)
- Modify: `crates/evolver-tui/src/views/dashboard.rs` (show merge mode badge)

**Step 1: Update ideas view to show priority**

In `crates/evolver-tui/src/views/ideas.rs`, when rendering each idea row, add a priority indicator:

```rust
let priority = val.get("user_priority").and_then(|v| v.as_i64()).unwrap_or(0);
let priority_indicator = match priority {
    p if p >= 2 => "++ ",
    p if p == 1 => "+  ",
    p if p == -1 => "-  ",
    p if p <= -2 => "-- ",
    _ => "   ",
};
// Prepend to the line text
let line_text = format!("{}{}", priority_indicator, existing_text);
```

Update the footer to show action hints:

```rust
// Ideas view footer
" +/-: priority | d: delete | a: add idea | R: retry | j/k: navigate"
```

**Step 2: Update merge queue view**

In `crates/evolver-tui/src/views/merge_queue.rs`, filter ideas by `MergePending` status and render with approve/reject hints:

```rust
// Filter for MergePending ideas
let pending: Vec<_> = app.ideas.iter()
    .filter(|i| i.get("status").and_then(|s| s.as_str()) == Some("MergePending"))
    .collect();

// Show merge mode toggle status
let mode_text = format!("Merge Mode: {} | m: toggle", app.merge_mode);

// Footer
" y: approve | n: reject | m: toggle mode | Enter: view diff"
```

**Step 3: Update dashboard header to show merge mode**

In `crates/evolver-tui/src/views/dashboard.rs`, add merge mode badge to the header when in Manual mode:

```rust
// After the status_text span, add:
if app.merge_mode == "Manual" {
    let pending_count = app.ideas.iter()
        .filter(|i| i.get("status").and_then(|s| s.as_str()) == Some("MergePending"))
        .count();
    // Add span: "MANUAL (N pending)"
    spans.push(Span::raw(" | "));
    spans.push(Span::styled(
        format!("MANUAL ({})", pending_count),
        Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
    ));
}
```

**Step 4: Add input bar rendering**

Create a helper function that renders the input bar when `app.input_mode` is `Some`:

```rust
// In the view that's active (or as a global overlay at the bottom):
if let Some(ref input) = app.input_mode {
    let input_text = Line::from(vec![
        Span::styled(&input.prompt, Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
        Span::raw(&input.buffer),
        Span::styled("_", Style::default().fg(Color::White).add_modifier(Modifier::SLOW_BLINK)),
    ]);
    let input_bar = Paragraph::new(input_text)
        .block(Block::default().borders(Borders::ALL).title(" Input "));
    f.render_widget(input_bar, footer_area);
}
```

**Step 5: Run tests**

Run: `cargo test -p evolver-tui`
Expected: All pass (existing view tests should still work since mock data won't have user_priority).

**Step 6: Commit**

```bash
git add crates/evolver-tui/src/views/ideas.rs crates/evolver-tui/src/views/merge_queue.rs crates/evolver-tui/src/views/dashboard.rs
git commit -m "feat: update TUI views with priority display, merge controls, and input bar"
```

---

## Summary

| Task | Component | Scope |
|------|-----------|-------|
| 1 | DB + Types | Migration, new columns, steering table, MergePending status |
| 2 | Server | Idea curation endpoints (priority, add, retry) |
| 3 | Server | Steering + merge control endpoints |
| 4 | Pipeline | Allocator priority scoring, review merge mode, steering seeding |
| 5 | TUI Client | New HTTP methods for all endpoints |
| 6 | TUI App | Input mode, action keys, action queue |
| 7 | TUI Main | Action dispatch loop, polling |
| 8 | TUI Views | Priority display, merge queue, input bar |

Tasks 1-4 are backend (daemon + core). Tasks 5-8 are frontend (TUI).
Tasks 1 must be done first. Tasks 2-3 depend on 1. Task 4 depends on 1.
Tasks 5-8 depend on 2-3 (need endpoints to exist). They can be done in order 5→6→7→8.
