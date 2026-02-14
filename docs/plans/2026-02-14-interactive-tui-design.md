# Interactive TUI Design

**Goal:** Transform the evolver TUI from a passive viewer into an optional control surface where users can influence the autonomous evolution pipeline without interrupting it.

**Principle:** Non-blocking. The pipeline keeps running. User actions modify state that the pipeline picks up on its next cycle. Autonomous by default, interactive when present.

---

## 1. Architecture — User Actions as API Commands

The TUI sends commands to the daemon's HTTP API. The pipeline reads updated state naturally.

### New API Endpoints

| Endpoint | Method | Purpose |
|---|---|---|
| `/ideas/:id/priority` | PATCH | Set priority (-2 to +2) or delete |
| `/ideas` | POST | Add a user-submitted idea |
| `/ideas/:id/retry` | POST | Re-queue a failed idea for execution |
| `/steering` | GET/PUT | Get/set axis weights |
| `/merge-mode` | GET/PUT | Toggle auto-merge vs require-approval |
| `/merge-queue/:id/approve` | POST | Approve a pending merge |
| `/merge-queue/:id/reject` | POST | Reject a pending merge |

No new background threads or channels. REST endpoints write state; pipeline phases read it.

---

## 2. Idea Curation — Priority, Delete, Add, Retry

### Priority System

Each idea gets a `user_priority` field (integer, default 0, range -2 to +2). The allocator uses `user_priority` as a weighted factor in idea scoring. A value of -99 means "deleted by user" — the idea is skipped entirely.

### TUI Keybinds (Ideas View)

- `+` / `-` — bump priority up/down on selected idea
- `d` — mark idea as deleted (with confirmation)
- `a` — enter inline input mode: type title, Enter, type description, Enter. POSTed as user-submitted idea with `pool: "Exploit"` and `user_priority: +1`.
- `R` — retry a failed idea (re-queues as `Queued`, budget resets)

### User-Submitted Ideas

Stored in the `ideas` table with `source: "user"` (vs `source: "agent"`). Skip ideation — injected directly into the queue for allocation. The allocator treats them like any other idea.

### DB Changes

- Add `user_priority INTEGER DEFAULT 0` to `ideas` table
- Add `source TEXT DEFAULT 'agent'` to `ideas` table

---

## 3. Steering Axes — Weight Sliders

### How It Works

Users assign a weight (0-10, default 5) to each improvement axis. Weights flow into:

1. **Ideation** — prompt includes weights so agents generate more ideas in boosted directions.
2. **Allocation** — idea priority score is multiplied by the weight of its matching axis.

### Storage

New `steering` table:

| Column | Type |
|---|---|
| axis | TEXT PRIMARY KEY |
| weight | INTEGER DEFAULT 5 |
| updated_at | TEXT |

Seeded from Discovery phase axes. New axes get default weight 5.

### TUI (`:steer` command or keybind)

- Each axis shown as a labeled row with visual bar (0-10)
- `j/k` to navigate axes, `h/l` or `left/right` to adjust weight
- Changes sent to daemon immediately (PATCH `/steering`)
- Weight 0 effectively blocks that axis

### Pipeline Integration

Orchestrator reads steering weights at the start of each generation. No mid-generation changes.

---

## 4. Merge Approval — Optional Gate

### Merge Mode

Global toggle: `auto` (default) or `manual`. In `auto`, review phase merges passing ideas as today. In `manual`, passing ideas enter `MergePending` status instead.

### Status Flow

```
Queued -> Executing -> Validated -> Evaluated -> ReviewPassed -> Merged
                                                              \-> MergePending (manual mode)
```

`MergePending` ideas wait for user action. Pipeline continues running new generations.

### TUI (Merge Queue View)

- Shows all `MergePending` ideas with scores, diff stats, feedback
- `Enter` — expand to see full diff inline (scrollable)
- `y` — approve merge
- `n` — reject (marks as `Failed` with reason `user_rejected`)
- `m` — toggle merge mode auto/manual

### Dashboard Indicator

Header shows `MANUAL` badge when active. Shows count: `MANUAL (3 pending)`.

### Config

Merge mode persisted in `steering` table as `_merge_mode`. Also settable in `.evolver/config.toml` as `merge_mode = "auto"`.

---

## 5. TUI Input Layer

### Three Modes

```
Normal -> Command    (press ':')
Normal -> Input      (press 'a' on Ideas view, or other action keys)
Input  -> Normal     (Enter to submit, Esc to cancel)
Command -> Normal    (Enter to execute, Esc to cancel)
```

### Input Mode

- Text input bar replaces footer
- Shows prompt label: "Idea title: ", "Description: ", etc.
- Supports typing, backspace, cursor left/right
- Multi-field inputs are sequential (title then description)
- Esc cancels the whole action

### Action Routing

Action keys are context-sensitive to the current view:

| Key | View | Action |
|---|---|---|
| `+` / `-` | Ideas | Priority up/down |
| `d` | Ideas | Delete idea |
| `a` | Ideas | Add custom idea (enters Input mode) |
| `R` | Ideas | Retry failed idea |
| `y` / `n` | Merge Queue | Approve / reject |
| `m` | Merge Queue | Toggle merge mode |
| `h` / `l` | Steering | Adjust axis weight down/up |

Actions only work when the selected item is in a valid state.

---

## 6. API-TUI Communication

### New DaemonClient Methods

```rust
// Idea curation
fn set_idea_priority(&self, id: &str, priority: i32) -> Result<()>
fn delete_idea(&self, id: &str) -> Result<()>
fn add_idea(&self, title: &str, description: &str) -> Result<Idea>
fn retry_idea(&self, id: &str) -> Result<()>

// Steering
fn get_steering(&self) -> Result<Vec<SteeringAxis>>
fn set_axis_weight(&self, axis: &str, weight: u32) -> Result<()>

// Merge control
fn get_merge_mode(&self) -> Result<MergeMode>
fn set_merge_mode(&self, mode: MergeMode) -> Result<()>
fn approve_merge(&self, id: &str) -> Result<()>
fn reject_merge(&self, id: &str) -> Result<()>
```

### App State Additions

```rust
pub steering: Vec<SteeringAxis>,    // cached from daemon
pub merge_mode: MergeMode,          // auto or manual
pub input_mode: Option<InputState>, // active text input
pub pending_merges: Vec<Value>,     // MergePending ideas
```

### Polling

Existing status poll adds `/steering` fetch and filters `MergePending` ideas. Same cadence — no new WebSocket needed.
