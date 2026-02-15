# Multi-Project Support Design

**Goal:** Allow the TUI to switch between multiple running daemon instances, each managing a separate project, with automatic daemon registration and port assignment.

**Principle:** One daemon per project. A lightweight registry file tracks running daemons. The TUI reads the registry to discover and switch between projects.

---

## 1. Daemon Registry

When a daemon starts, it writes an entry to `~/.evolver/daemons.json`:

```json
[
  {
    "project_path": "/Users/eranshir/projects/thailand2026",
    "project_name": "thailand2026",
    "port": 3742,
    "pid": 12345,
    "started_at": "2026-02-15T07:00:00Z"
  },
  {
    "project_path": "/Users/eranshir/projects/my-saas",
    "project_name": "my-saas",
    "port": 3743,
    "pid": 12346,
    "started_at": "2026-02-15T07:10:00Z"
  }
]
```

`project_name` is derived from the directory name (last path component). The daemon:
- **On startup**: reads existing entries, appends its own, writes back. Uses file locking (`flock`) to prevent races if two daemons start simultaneously.
- **On clean shutdown**: removes its entry.
- **Stale cleanup**: the TUI pings each registered daemon on connect. If unreachable, it marks the entry as stale and removes it. The PID field enables a quick `kill -0` check too.

---

## 2. Daemon Changes

### New `/info` endpoint

```
GET /info -> { "project_name": "thailand2026", "project_path": "/Users/...", "port": 3742 }
```

The TUI calls this on connect to display the project name in the header. Also used to verify the daemon is alive and serving the expected project.

### Registry module (`crates/evolver-core/src/daemon_registry.rs`)

- `register_daemon(path, port, pid)` — append entry with flock
- `unregister_daemon(port)` — remove entry with flock
- `list_daemons()` — read and return all entries
- `cleanup_stale()` — remove entries where PID is dead (`kill -0` check)

Goes in `evolver-core` so both daemon and TUI can use it. The daemon calls `register_daemon` on startup (in `main.rs` after binding the port) and `unregister_daemon` in a shutdown hook.

### Auto-port assignment

- Default is `3742` for the first daemon
- If port 3742 is taken, the daemon reads `~/.evolver/daemons.json` to find which ports are in use, then picks the next available one in the range `3742-3799`
- If `--port` is explicitly provided, use exactly that port (error if taken)
- The daemon logs: `Listening on port 3745 (auto-assigned)`

Logic:
1. Try the default port (3742)
2. If bind fails with "address in use", read the registry, collect used ports, try the next unused port in range
3. Register the final port in `daemons.json`

---

## 3. TUI Project Switching

### Header bar

Current: `evolver-rs | Gen 0 | disconnected | STOPPED | 00:15:32`

Updated: `thailand2026 | Gen 3 | connected | RUNNING | 00:15:32 | [1/3]`

Where `[1/3]` means "project 1 of 3 registered". The project name replaces the static "evolver-rs" text.

### Switching

- **Tab**: switch to next project. TUI reads `~/.evolver/daemons.json`, connects to the next daemon's URL, resets all app state, starts polling the new daemon.
- **Shift+Tab**: switch to previous project.
- If only one project is registered, Tab does nothing.
- If the target daemon is unreachable, the TUI shows "disconnected" state and removes the stale entry from the registry.

### On TUI startup

1. Read `~/.evolver/daemons.json`
2. If `--port` was provided, connect to that specific daemon
3. Otherwise, connect to the first registered daemon
4. If no daemons registered, show "No projects running — start a daemon with `evolver --project <path> run`"

### State reset on switch

Switching clears `ideas`, `agents`, `failures`, `history_text`, `steering`, `merge_mode`, all `scroll_offsets`, `input_mode`, and resets `status` to default. The TUI immediately starts polling the new daemon.

---

## 4. TUI Client Changes

### New `ProjectConnection` struct

```rust
pub struct ProjectConnection {
    pub client: DaemonClient,
    pub project_name: String,
    pub project_path: String,
    pub port: u16,
}
```

### New `ProjectManager`

```rust
pub struct ProjectManager {
    projects: Vec<DaemonEntry>,   // from daemons.json
    current_index: usize,
    current: Option<ProjectConnection>,
}
```

Methods:
- `load()` — reads `~/.evolver/daemons.json`, calls `cleanup_stale()`
- `connect(index)` — creates `DaemonClient`, calls `/info`, returns `ProjectConnection`
- `next()` / `prev()` — cycle `current_index`, reconnect
- `current()` — returns the active `ProjectConnection`
- `count()` — number of registered projects

The existing `DaemonClient` stays unchanged — `ProjectManager` just creates/swaps instances of it.

### App state additions

```rust
pub project_name: String,     // displayed in header
pub project_count: usize,     // for [N/M] indicator
pub project_index: usize,     // current project index
```

---

## 5. Full Flow

**Starting daemons:**
```
$ evolver --project ~/thailand2026 run
Listening on port 3742
Registered in ~/.evolver/daemons.json

$ evolver --project ~/my-saas run
Port 3742 in use. Trying next...
Listening on port 3743 (auto-assigned)
Registered in ~/.evolver/daemons.json
```

**Opening the TUI:**
```
$ evolver tui
# Reads daemons.json, connects to first project (thailand2026 on 3742)
# Header: thailand2026 | Gen 3 | connected | RUNNING | 00:15:32 | [1/2]
```

**Switching:**
- Tab -> my-saas on 3743, state reset
- Tab -> wraps to thailand2026
- Shift+Tab -> back to my-saas

**Daemon stops:**
- Clean shutdown: entry removed from `daemons.json`
- Crash: TUI detects unreachable on next switch, removes stale entry, skips to next

**TUI with no daemons:**
- "No projects running — start a daemon with `evolver --project <path> run`"

---

## 6. Files Touched

| File | Change |
|------|--------|
| New: `crates/evolver-core/src/daemon_registry.rs` | Registry file read/write/cleanup |
| Modify: `crates/evolver-core/src/lib.rs` | Export daemon_registry module |
| Modify: `crates/evolver-daemon/src/main.rs` | Auto-port, register/unregister |
| Modify: `crates/evolver-daemon/src/server.rs` | Add `/info` route |
| New: `crates/evolver-tui/src/project_manager.rs` | ProjectManager, ProjectConnection |
| Modify: `crates/evolver-tui/src/app.rs` | project_name, project_count fields |
| Modify: `crates/evolver-tui/src/lib.rs` | Tab/Shift+Tab handling, swap client |
| Modify: `crates/evolver-tui/src/views/dashboard.rs` | Header with project name and [N/M] |
