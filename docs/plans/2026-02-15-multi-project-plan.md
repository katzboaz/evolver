# Multi-Project Support Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Enable the TUI to switch between multiple running daemon instances, with automatic daemon registration, port assignment, and Tab-based project cycling.

**Architecture:** A shared registry file (`~/.evolver/daemons.json`) tracks running daemon instances. Each daemon auto-registers on startup and unregisters on shutdown. The TUI reads the registry to discover projects and switches between them with Tab/Shift+Tab, resetting all state on switch.

**Tech Stack:** Rust, serde_json (registry file), fs2 (file locking), axum (new `/info` endpoint), ratatui (TUI header update).

---

## Task 1: Daemon Registry Module

Create a shared module in `evolver-core` for reading/writing the daemon registry file.

**Files:**
- Create: `crates/evolver-core/src/daemon_registry.rs`
- Modify: `crates/evolver-core/src/lib.rs`
- Modify: `crates/evolver-core/Cargo.toml`

**Step 1: Add `fs2` dependency to evolver-core**

In `crates/evolver-core/Cargo.toml`, add under `[dependencies]`:

```toml
fs2 = "0.4"
```

**Step 2: Create the daemon_registry module**

Create `crates/evolver-core/src/daemon_registry.rs`:

```rust
use std::io::{Read, Seek, Write};
use std::path::PathBuf;

use fs2::FileExt;
use serde::{Deserialize, Serialize};

/// A single entry in the daemon registry file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonEntry {
    pub project_path: String,
    pub project_name: String,
    pub port: u16,
    pub pid: u32,
    pub started_at: String,
}

/// Path to the global daemon registry file.
pub fn registry_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".evolver")
        .join("daemons.json")
}

/// Read all daemon entries from the registry.
/// Returns an empty list if the file doesn't exist.
pub fn list_daemons() -> Vec<DaemonEntry> {
    let path = registry_path();
    match std::fs::read_to_string(&path) {
        Ok(contents) => serde_json::from_str(&contents).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// Register a daemon in the registry file.
/// Uses file locking to prevent races between concurrent daemon starts.
pub fn register_daemon(project_path: &str, project_name: &str, port: u16) -> std::io::Result<()> {
    let path = registry_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    file.lock_exclusive()?;

    let mut contents = String::new();
    let mut file = file;
    file.read_to_string(&mut contents)?;

    let mut entries: Vec<DaemonEntry> = if contents.is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&contents).unwrap_or_default()
    };

    // Remove any existing entry for this port or project path
    entries.retain(|e| e.port != port && e.project_path != project_path);

    entries.push(DaemonEntry {
        project_path: project_path.to_string(),
        project_name: project_name.to_string(),
        port,
        pid: std::process::id(),
        started_at: chrono::Utc::now().to_rfc3339(),
    });

    file.set_len(0)?;
    file.seek(std::io::SeekFrom::Start(0))?;
    let json = serde_json::to_string_pretty(&entries)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    file.write_all(json.as_bytes())?;
    file.unlock()?;

    Ok(())
}

/// Unregister a daemon by port.
pub fn unregister_daemon(port: u16) -> std::io::Result<()> {
    let path = registry_path();
    if !path.exists() {
        return Ok(());
    }

    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)?;
    file.lock_exclusive()?;

    let mut contents = String::new();
    let mut file = file;
    file.read_to_string(&mut contents)?;

    let mut entries: Vec<DaemonEntry> = serde_json::from_str(&contents).unwrap_or_default();
    entries.retain(|e| e.port != port);

    file.set_len(0)?;
    file.seek(std::io::SeekFrom::Start(0))?;
    let json = serde_json::to_string_pretty(&entries)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    file.write_all(json.as_bytes())?;
    file.unlock()?;

    Ok(())
}

/// Remove entries whose PIDs are no longer running.
pub fn cleanup_stale() -> std::io::Result<()> {
    let path = registry_path();
    if !path.exists() {
        return Ok(());
    }

    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)?;
    file.lock_exclusive()?;

    let mut contents = String::new();
    let mut file = file;
    file.read_to_string(&mut contents)?;

    let entries: Vec<DaemonEntry> = serde_json::from_str(&contents).unwrap_or_default();
    let alive: Vec<DaemonEntry> = entries
        .into_iter()
        .filter(|e| is_pid_alive(e.pid))
        .collect();

    file.set_len(0)?;
    file.seek(std::io::SeekFrom::Start(0))?;
    let json = serde_json::to_string_pretty(&alive)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    file.write_all(json.as_bytes())?;
    file.unlock()?;

    Ok(())
}

/// Check if a PID is still alive using kill(pid, 0).
fn is_pid_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// Find the next available port starting from `base`, skipping ports already
/// registered in daemons.json.
pub fn next_available_port(base: u16) -> u16 {
    let entries = list_daemons();
    let used: std::collections::HashSet<u16> = entries.iter().map(|e| e.port).collect();
    for port in base..base + 58 {
        if !used.contains(&port) {
            return port;
        }
    }
    base + 58 // fallback
}
```

**Step 3: Add `libc` dependency to evolver-core**

In `crates/evolver-core/Cargo.toml`, add:

```toml
libc = "0.2"
```

**Step 4: Export the module**

In `crates/evolver-core/src/lib.rs`, add:

```rust
pub mod daemon_registry;
```

**Step 5: Write tests**

Add to the bottom of `daemon_registry.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_path_exists() {
        let path = registry_path();
        assert!(path.to_string_lossy().contains("daemons.json"));
    }

    #[test]
    fn test_list_empty_registry() {
        // When file doesn't exist, should return empty vec
        let entries = list_daemons();
        // May or may not be empty depending on system state, just check it doesn't panic
        let _ = entries;
    }

    #[test]
    fn test_register_and_unregister() {
        // Use a temp file approach — we test the serialization logic
        let entry = DaemonEntry {
            project_path: "/tmp/test-project".to_string(),
            project_name: "test-project".to_string(),
            port: 9999,
            pid: std::process::id(),
            started_at: "2026-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_string(&vec![entry]).unwrap();
        let entries: Vec<DaemonEntry> = serde_json::from_str(&json).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].port, 9999);
        assert_eq!(entries[0].project_name, "test-project");
    }

    #[test]
    fn test_next_available_port() {
        // With no entries, should return base
        // Note: this reads the actual registry, but port 9900+ should be free
        let port = next_available_port(9900);
        assert!(port >= 9900);
    }

    #[test]
    fn test_is_pid_alive_self() {
        assert!(is_pid_alive(std::process::id()));
    }

    #[test]
    fn test_is_pid_alive_dead() {
        // PID 99999999 almost certainly doesn't exist
        assert!(!is_pid_alive(99999999));
    }
}
```

**Step 6: Run tests**

Run: `cargo test -p evolver-core`
Expected: All pass.

**Step 7: Commit**

```bash
git add crates/evolver-core/Cargo.toml crates/evolver-core/src/lib.rs crates/evolver-core/src/daemon_registry.rs
git commit -m "feat: add daemon registry module for multi-project tracking"
```

---

## Task 2: Server `/info` Endpoint and Daemon Registration

Add a `/info` endpoint and wire registration/unregistration into the daemon lifecycle.

**Files:**
- Modify: `crates/evolver-daemon/src/server.rs` (add `/info` route)
- Modify: `crates/evolver-daemon/src/main.rs` (register/unregister, auto-port, store project info in AppState)

**Step 1: Add project info to AppState**

In `crates/evolver-daemon/src/server.rs`, add fields to `AppState`:

```rust
pub struct AppState {
    // ... existing fields ...
    pub project_name: String,
    pub project_path: String,
}
```

**Step 2: Add `/info` route and handler**

In `server.rs`, add to `router()`:

```rust
.route("/info", get(handle_info))
```

Add handler:

```rust
async fn handle_info(
    State(state): State<AppState>,
) -> impl IntoResponse {
    Json(serde_json::json!({
        "project_name": state.project_name,
        "project_path": state.project_path,
        "port": state.project_path, // note: we don't store port in AppState, derive from listener
    }))
}
```

Actually, let's add `port: u16` to AppState too for the `/info` response:

```rust
pub struct AppState {
    // ... existing fields ...
    pub project_name: String,
    pub project_path: String,
    pub port: u16,
}
```

Handler:

```rust
async fn handle_info(State(state): State<AppState>) -> impl IntoResponse {
    Json(serde_json::json!({
        "project_name": state.project_name,
        "project_path": state.project_path,
        "port": state.port,
    }))
}
```

**Step 3: Update main.rs — auto-port, register, unregister, pass project info to AppState**

In `crates/evolver-daemon/src/main.rs`, in the `Commands::Run` branch:

1. After `project_path` is canonicalized, derive `project_name`:

```rust
let project_name = project_path
    .file_name()
    .and_then(|n| n.to_str())
    .unwrap_or("unknown")
    .to_string();
```

2. Replace the port binding with auto-port logic:

```rust
let port = cli.port;
let listener = match tokio::net::TcpListener::bind(format!("0.0.0.0:{}", port)).await {
    Ok(l) => {
        println!("Listening on port {}", port);
        l
    }
    Err(_) if port == 3742 => {
        // Default port in use — find next available
        let next = evolver_core::daemon_registry::next_available_port(port);
        let l = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", next)).await?;
        println!("Port {} in use. Listening on port {} (auto-assigned)", port, next);
        l
    }
    Err(e) => {
        eprintln!("Failed to bind port {}: {}", port, e);
        std::process::exit(1);
    }
};
let actual_port = listener.local_addr()?.port();
let daemon_url = format!("http://127.0.0.1:{}", actual_port);
```

3. Register daemon after binding:

```rust
if let Err(e) = evolver_core::daemon_registry::register_daemon(
    &project_path.display().to_string(),
    &project_name,
    actual_port,
) {
    eprintln!("Warning: failed to register daemon: {}", e);
}
```

4. Pass project info to AppState:

```rust
let app_state = evolver_daemon::server::AppState {
    // ... existing fields ...
    project_name: project_name.clone(),
    project_path: project_path.display().to_string(),
    port: actual_port,
};
```

5. Add unregister before exit (after TUI exits):

```rust
// TUI exited — shut down
let _ = evolver_core::daemon_registry::unregister_daemon(actual_port);
server_handle.abort();
orch_handle.abort();
```

6. Update the `daemon_url` variable used by the TUI to use `actual_port`:

The line `let daemon_url = format!("http://127.0.0.1:{}", cli.port);` at line 75 should be REMOVED — we now compute `daemon_url` after port binding. All CLI subcommands that use `daemon_url` (Status, Stop, Pause, etc.) still use `cli.port` directly.

**Step 4: Update test_app_state in server.rs tests**

Find the `test_app_state()` helper in server.rs tests and add the new fields:

```rust
fn test_app_state() -> AppState {
    // ... existing setup ...
    AppState {
        // ... existing fields ...
        project_name: "test-project".to_string(),
        project_path: "/tmp/test".to_string(),
        port: 3742,
    }
}
```

**Step 5: Run tests**

Run: `cargo test -p evolver-daemon`
Expected: All pass.

**Step 6: Commit**

```bash
git add crates/evolver-daemon/src/server.rs crates/evolver-daemon/src/main.rs
git commit -m "feat: add /info endpoint, auto-port assignment, and daemon registration"
```

---

## Task 3: TUI ProjectManager

Create the ProjectManager that reads the registry and manages project switching.

**Files:**
- Create: `crates/evolver-tui/src/project_manager.rs`
- Modify: `crates/evolver-tui/src/lib.rs` (export module)

**Step 1: Create project_manager.rs**

```rust
use anyhow::Result;
use evolver_core::daemon_registry::{self, DaemonEntry};

use crate::client::DaemonClient;

/// An active connection to a specific project's daemon.
pub struct ProjectConnection {
    pub client: DaemonClient,
    pub project_name: String,
    pub project_path: String,
    pub port: u16,
}

/// Manages discovery and switching between multiple project daemons.
pub struct ProjectManager {
    entries: Vec<DaemonEntry>,
    current_index: usize,
}

impl ProjectManager {
    /// Create a new ProjectManager by reading the daemon registry.
    /// Cleans up stale entries (dead PIDs) on load.
    pub fn load() -> Self {
        let _ = daemon_registry::cleanup_stale();
        let entries = daemon_registry::list_daemons();
        Self {
            entries,
            current_index: 0,
        }
    }

    /// Reload entries from the registry (e.g., after a daemon starts/stops).
    pub fn reload(&mut self) {
        let _ = daemon_registry::cleanup_stale();
        self.entries = daemon_registry::list_daemons();
        if self.current_index >= self.entries.len() {
            self.current_index = 0;
        }
    }

    /// Number of registered projects.
    pub fn count(&self) -> usize {
        self.entries.len()
    }

    /// Current project index (1-based for display).
    pub fn current_display_index(&self) -> usize {
        self.current_index + 1
    }

    /// Connect to the project at the current index.
    /// Returns None if no projects are registered.
    pub async fn connect_current(&self) -> Option<ProjectConnection> {
        let entry = self.entries.get(self.current_index)?;
        let url = format!("http://127.0.0.1:{}", entry.port);
        let client = DaemonClient::new(&url);

        // Try to get project info from daemon, fall back to registry data
        let (name, path) = match client.get_info().await {
            Ok(info) => (
                info.get("project_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&entry.project_name)
                    .to_string(),
                info.get("project_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&entry.project_path)
                    .to_string(),
            ),
            Err(_) => (entry.project_name.clone(), entry.project_path.clone()),
        };

        Some(ProjectConnection {
            client,
            project_name: name,
            project_path: path,
            port: entry.port,
        })
    }

    /// Switch to the next project. Returns true if the index changed.
    pub fn next(&mut self) -> bool {
        if self.entries.len() <= 1 {
            return false;
        }
        self.current_index = (self.current_index + 1) % self.entries.len();
        true
    }

    /// Switch to the previous project. Returns true if the index changed.
    pub fn prev(&mut self) -> bool {
        if self.entries.len() <= 1 {
            return false;
        }
        if self.current_index == 0 {
            self.current_index = self.entries.len() - 1;
        } else {
            self.current_index -= 1;
        }
        true
    }

    /// Find a project by port and set it as current. Returns true if found.
    pub fn select_by_port(&mut self, port: u16) -> bool {
        if let Some(idx) = self.entries.iter().position(|e| e.port == port) {
            self.current_index = idx;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entries(n: usize) -> Vec<DaemonEntry> {
        (0..n)
            .map(|i| DaemonEntry {
                project_path: format!("/tmp/project-{}", i),
                project_name: format!("project-{}", i),
                port: 3742 + i as u16,
                pid: std::process::id(),
                started_at: "2026-01-01T00:00:00Z".to_string(),
            })
            .collect()
    }

    #[test]
    fn test_next_wraps_around() {
        let mut pm = ProjectManager {
            entries: make_entries(3),
            current_index: 0,
        };
        assert!(pm.next());
        assert_eq!(pm.current_index, 1);
        assert!(pm.next());
        assert_eq!(pm.current_index, 2);
        assert!(pm.next());
        assert_eq!(pm.current_index, 0); // wrapped
    }

    #[test]
    fn test_prev_wraps_around() {
        let mut pm = ProjectManager {
            entries: make_entries(3),
            current_index: 0,
        };
        assert!(pm.prev());
        assert_eq!(pm.current_index, 2); // wrapped to end
    }

    #[test]
    fn test_single_project_no_switch() {
        let mut pm = ProjectManager {
            entries: make_entries(1),
            current_index: 0,
        };
        assert!(!pm.next());
        assert!(!pm.prev());
        assert_eq!(pm.current_index, 0);
    }

    #[test]
    fn test_no_projects() {
        let mut pm = ProjectManager {
            entries: Vec::new(),
            current_index: 0,
        };
        assert!(!pm.next());
        assert_eq!(pm.count(), 0);
    }

    #[test]
    fn test_select_by_port() {
        let mut pm = ProjectManager {
            entries: make_entries(3),
            current_index: 0,
        };
        assert!(pm.select_by_port(3744));
        assert_eq!(pm.current_index, 2);
        assert!(!pm.select_by_port(9999)); // not found
    }

    #[test]
    fn test_display_index_is_one_based() {
        let pm = ProjectManager {
            entries: make_entries(3),
            current_index: 0,
        };
        assert_eq!(pm.current_display_index(), 1);
    }
}
```

**Step 2: Add `get_info` method to DaemonClient**

In `crates/evolver-tui/src/client.rs`, add:

```rust
/// Fetch project info from the daemon.
pub async fn get_info(&self) -> Result<serde_json::Value> {
    let url = format!("{}/info", self.base_url);
    let resp = self.client.get(&url).send().await?.json::<serde_json::Value>().await?;
    Ok(resp)
}
```

**Step 3: Export module**

In `crates/evolver-tui/src/lib.rs`, add at the top:

```rust
pub mod project_manager;
```

**Step 4: Run tests**

Run: `cargo test -p evolver-tui`
Expected: All pass.

**Step 5: Commit**

```bash
git add crates/evolver-tui/src/project_manager.rs crates/evolver-tui/src/client.rs crates/evolver-tui/src/lib.rs
git commit -m "feat: add ProjectManager for multi-project switching"
```

---

## Task 4: TUI App State and Key Handling for Project Switching

Add project fields to App and handle Tab/Shift+Tab keys.

**Files:**
- Modify: `crates/evolver-tui/src/app.rs`

**Step 1: Add project fields to App**

Add to the `App` struct:

```rust
/// Name of the currently connected project.
pub project_name: String,
/// Total number of registered projects.
pub project_count: usize,
/// Current project index (1-based for display).
pub project_index: usize,
```

Initialize in `App::new()`:

```rust
project_name: String::new(),
project_count: 0,
project_index: 0,
```

**Step 2: Add `reset_state` method**

```rust
/// Reset all data state (called on project switch).
pub fn reset_state(&mut self) {
    self.status = None;
    self.ideas.clear();
    self.agents.clear();
    self.history_text.clear();
    self.failures.clear();
    self.steering.clear();
    self.merge_mode = "Auto".to_string();
    self.scroll_offsets.clear();
    self.input_mode = None;
    self.pending_actions.clear();
    self.command_mode = false;
    self.command_input.clear();
    self.connection_ok = false;
    self.activity_log.clear();
    self.current_view = View::Dashboard;
}
```

**Step 3: Add `SwitchProject` to AppCommand**

In the `AppCommand` enum, add:

```rust
pub enum AppCommand {
    Run,
    Pause,
    Stop,
    NextProject,
    PrevProject,
}
```

**Step 4: Handle Tab/Shift+Tab in key handling**

In `handle_key`, add BEFORE the command mode check (but after input mode and quit checks):

```rust
KeyCode::Tab => {
    return Some(AppCommand::NextProject);
}
KeyCode::BackTab => {
    return Some(AppCommand::PrevProject);
}
```

**Step 5: Write tests**

```rust
#[test]
fn test_reset_state_clears_everything() {
    let mut app = App::new();
    app.ideas = vec![serde_json::json!({"id": "test"})];
    app.history_text = "some history".to_string();
    app.current_view = View::Ideas;
    app.project_name = "old-project".to_string();
    app.reset_state();
    assert!(app.ideas.is_empty());
    assert!(app.history_text.is_empty());
    assert_eq!(app.current_view, View::Dashboard);
}

#[test]
fn test_tab_returns_next_project() {
    let mut app = App::new();
    let cmd = app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(cmd, Some(AppCommand::NextProject));
}

#[test]
fn test_shift_tab_returns_prev_project() {
    let mut app = App::new();
    let cmd = app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
    assert_eq!(cmd, Some(AppCommand::PrevProject));
}
```

**Step 6: Run tests**

Run: `cargo test -p evolver-tui`
Expected: All pass.

**Step 7: Commit**

```bash
git add crates/evolver-tui/src/app.rs
git commit -m "feat: add project state fields, reset_state, and Tab/Shift+Tab handling"
```

---

## Task 5: Wire ProjectManager into TUI Main Loop

Replace the single-client TUI with ProjectManager-based multi-project support.

**Files:**
- Modify: `crates/evolver-tui/src/lib.rs`

**Step 1: Update `run()` to use ProjectManager**

Replace the current `run()` function signature and body:

```rust
pub async fn run(daemon_url: &str) -> anyhow::Result<()> {
    let mut manager = project_manager::ProjectManager::load();

    // If a specific URL was given, try to select that port
    if let Some(port) = daemon_url
        .rsplit(':')
        .next()
        .and_then(|p| p.parse::<u16>().ok())
    {
        manager.select_by_port(port);
    }

    // Set up the terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new();
    let result = run_multi_project_loop(&mut terminal, &mut app, &mut manager, daemon_url).await;

    // Restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    result
}
```

**Step 2: Create `run_multi_project_loop`**

This function manages the project lifecycle — connecting, running the event loop, and switching:

```rust
async fn run_multi_project_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    manager: &mut project_manager::ProjectManager,
    fallback_url: &str,
) -> anyhow::Result<()> {
    loop {
        // Connect to current project
        let conn = if manager.count() > 0 {
            manager.connect_current().await
        } else {
            None
        };

        let (client, project_name) = match conn {
            Some(c) => {
                let name = c.project_name.clone();
                (c.client, name)
            }
            None => {
                // Fall back to the URL passed via CLI
                (DaemonClient::new(fallback_url), "disconnected".to_string())
            }
        };

        // Update app project info
        app.project_name = project_name;
        app.project_count = manager.count();
        app.project_index = manager.current_display_index();

        // Set up WebSocket + polling for this project
        let (ws_tx, ws_rx) = mpsc::unbounded_channel::<ActivityEvent>();
        let ws_connected = Arc::new(AtomicBool::new(false));
        spawn_ws_listener(client.base_url(), ws_tx, ws_connected.clone());

        // Run event loop — returns when user quits or switches project
        let switch = run_loop(terminal, app, &client, ws_rx, ws_connected).await?;

        if app.should_quit {
            return Ok(());
        }

        // Project switch requested — reset and loop
        app.reset_state();
        manager.reload(); // re-read registry in case daemons started/stopped
    }
}
```

**Step 3: Update `run_loop` to return on project switch**

Modify `run_loop` to handle `NextProject`/`PrevProject` commands by breaking out instead of dispatching to the daemon. The function should return `Ok(())` normally — the outer loop checks `app.should_quit` to decide whether to exit or switch.

In the key handling section of `run_loop`, update the match:

```rust
if let Some(cmd) = app.handle_key(key) {
    match cmd {
        AppCommand::Run => { let _ = client.send_run().await; }
        AppCommand::Pause => { let _ = client.send_pause().await; }
        AppCommand::Stop => { let _ = client.send_stop().await; }
        AppCommand::NextProject => {
            manager_needs_next.store(true, Ordering::Relaxed);
            break; // exit run_loop, outer loop will switch
        }
        AppCommand::PrevProject => {
            manager_needs_prev.store(true, Ordering::Relaxed);
            break;
        }
    }
}
```

Actually, a simpler approach: just return the command from `run_loop` so the outer loop can handle it:

Change `run_loop` return type to `anyhow::Result<Option<AppCommand>>`:

```rust
async fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    client: &DaemonClient,
    mut ws_rx: mpsc::UnboundedReceiver<ActivityEvent>,
    ws_connected: Arc<AtomicBool>,
) -> anyhow::Result<Option<AppCommand>> {
    // ... existing code ...

    // In the key handler:
    if let Some(cmd) = app.handle_key(key) {
        match cmd {
            AppCommand::Run => { let _ = client.send_run().await; }
            AppCommand::Pause => { let _ = client.send_pause().await; }
            AppCommand::Stop => { let _ = client.send_stop().await; }
            AppCommand::NextProject | AppCommand::PrevProject => {
                return Ok(Some(cmd));
            }
        }
    }

    // ... at the end:
    if app.should_quit {
        return Ok(None);
    }
}
```

Then in `run_multi_project_loop`:

```rust
let result = run_loop(terminal, app, &client, ws_rx, ws_connected).await?;

if app.should_quit {
    return Ok(());
}

match result {
    Some(AppCommand::NextProject) => { manager.next(); }
    Some(AppCommand::PrevProject) => { manager.prev(); }
    _ => {}
}

app.reset_state();
manager.reload();
```

**Step 4: Update `DaemonClient::base_url()` to return owned String**

The `spawn_ws_listener` needs the URL. The `DaemonClient` already has `pub fn base_url(&self) -> &str`. This should work as-is.

**Step 5: Run `cargo build -p evolver-tui`**

Expected: Compiles.

**Step 6: Commit**

```bash
git add crates/evolver-tui/src/lib.rs
git commit -m "feat: wire ProjectManager into TUI main loop with Tab switching"
```

---

## Task 6: Update Dashboard Header with Project Info

Show the project name and `[N/M]` indicator in the dashboard header.

**Files:**
- Modify: `crates/evolver-tui/src/views/dashboard.rs`

**Step 1: Update header rendering**

Find the header rendering section in `dashboard.rs`. Replace the static "evolver-rs" text with `app.project_name`:

```rust
let project_label = if app.project_name.is_empty() {
    "evolver-rs".to_string()
} else {
    app.project_name.clone()
};

// Add project switcher indicator
let project_indicator = if app.project_count > 1 {
    format!(" [{}{}]", app.project_index, app.project_count)
} else {
    String::new()
};
```

Use `project_label` where "evolver-rs" was previously hardcoded, and append `project_indicator` to the header.

Also add to the footer hint text: `" Tab: switch project"` when `app.project_count > 1`.

**Step 2: Run tests**

Run: `cargo test -p evolver-tui`
Expected: All pass.

**Step 3: Commit**

```bash
git add crates/evolver-tui/src/views/dashboard.rs
git commit -m "feat: show project name and switcher indicator in TUI header"
```

---

## Summary

| Task | Component | Scope |
|------|-----------|-------|
| 1 | Core | Daemon registry module (read/write/cleanup daemons.json, auto-port) |
| 2 | Daemon | `/info` endpoint, auto-port binding, register/unregister lifecycle |
| 3 | TUI | ProjectManager + DaemonClient.get_info() |
| 4 | TUI App | Project fields, reset_state, Tab/Shift+Tab commands |
| 5 | TUI Main | Wire ProjectManager into event loop, project switching |
| 6 | TUI Views | Dashboard header with project name and [N/M] indicator |

**Dependencies:** Task 1 must be first. Tasks 2 and 3 depend on 1 (can run in parallel). Task 4 depends on 3. Task 5 depends on 2, 3, 4. Task 6 depends on 4.
