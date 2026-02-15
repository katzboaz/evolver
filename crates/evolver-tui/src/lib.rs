pub mod app;
pub mod client;
pub mod project_manager;
pub mod views;

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use futures::StreamExt;
use ratatui::prelude::CrosstermBackend;
use ratatui::Terminal;
use tokio::sync::mpsc;

use app::{ActivityEvent, App, AppCommand, EventLevel, UserAction, View};
use client::{DaemonClient, StatusResponse};

/// Run the TUI application against the given daemon URL.
///
/// This sets up the terminal, creates a ProjectManager for multi-project
/// support, runs the main event loop, and restores the terminal on exit.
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

    // Set up the terminal.
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new();
    let result = run_multi_project_loop(&mut terminal, &mut app, &mut manager, daemon_url).await;

    // Restore the terminal regardless of outcome.
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    result
}

/// Manages the multi-project lifecycle: connecting, running the event loop,
/// and switching projects on Tab/Shift+Tab.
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
        let result = run_loop(terminal, app, &client, ws_rx, ws_connected).await?;

        if app.should_quit {
            return Ok(());
        }

        // Project switch requested
        match result {
            Some(AppCommand::NextProject) => { manager.next(); }
            Some(AppCommand::PrevProject) => { manager.prev(); }
            _ => {}
        }

        app.reset_state();
        manager.reload(); // re-read registry in case daemons started/stopped
    }
}

/// Parse a DaemonEvent JSON string into a human-readable ActivityEvent.
fn parse_daemon_event(json: &str) -> Option<ActivityEvent> {
    let val: serde_json::Value = serde_json::from_str(json).ok()?;
    let now = chrono::Local::now().format("%H:%M:%S").to_string();

    // DaemonEvent is a Rust enum serialized by serde — it may be a string or an object.
    if let Some(s) = val.as_str() {
        // Simple variant like "PhaseChanged" won't appear — serde serializes with data
        return Some(ActivityEvent {
            timestamp: now,
            message: s.to_string(),
            level: EventLevel::Info,
        });
    }

    // Object variant: { "PhaseChanged": "Idle" } or { "WorkerStarted": { ... } } etc.
    if let Some(obj) = val.as_object() {
        if let Some(phase) = obj.get("PhaseChanged") {
            return Some(ActivityEvent {
                timestamp: now,
                message: format!("Phase changed to {}", phase.as_str().unwrap_or("?")),
                level: EventLevel::Info,
            });
        }
        if let Some(worker) = obj.get("WorkerStarted") {
            let title = worker.get("title").and_then(|v| v.as_str()).unwrap_or("?");
            let pool = worker.get("pool").and_then(|v| v.as_str()).unwrap_or("?");
            return Some(ActivityEvent {
                timestamp: now,
                message: format!("Worker started: {} ({})", title, pool),
                level: EventLevel::Info,
            });
        }
        if let Some(wc) = obj.get("WorkerCompleted") {
            let idea_id = wc.get("idea_id").and_then(|v| v.as_str()).unwrap_or("?");
            let short_id = if idea_id.len() > 8 { &idea_id[..8] } else { idea_id };
            let success = wc.get("success").and_then(|v| v.as_bool()).unwrap_or(false);
            let (msg, level) = if success {
                (format!("Worker completed {} successfully", short_id), EventLevel::Success)
            } else {
                (format!("Worker failed on {}", short_id), EventLevel::Error)
            };
            return Some(ActivityEvent { timestamp: now, message: msg, level });
        }
        if let Some(gc) = obj.get("GenerationCompleted") {
            let gen = gc.get("generation").and_then(|v| v.as_u64()).unwrap_or(0);
            let s = gc.get("successes").and_then(|v| v.as_u64()).unwrap_or(0);
            let f = gc.get("failures").and_then(|v| v.as_u64()).unwrap_or(0);
            return Some(ActivityEvent {
                timestamp: now,
                message: format!("Generation {} completed: {} successes, {} failures", gen, s, f),
                level: EventLevel::Success,
            });
        }
        if let Some(ig) = obj.get("IdeaGenerated") {
            let title = ig.get("title").and_then(|v| v.as_str()).unwrap_or("?");
            return Some(ActivityEvent {
                timestamp: now,
                message: format!("New idea: {}", title),
                level: EventLevel::Info,
            });
        }
        if let Some(err) = obj.get("Error") {
            let msg = err.as_str().unwrap_or("unknown error");
            return Some(ActivityEvent {
                timestamp: now,
                message: format!("Error: {}", msg),
                level: EventLevel::Error,
            });
        }
    }

    None
}

/// Spawn a background task that connects to the daemon WebSocket,
/// parses events, and sends them via the mpsc channel.
fn spawn_ws_listener(
    daemon_url: &str,
    tx: mpsc::UnboundedSender<ActivityEvent>,
    connected: Arc<AtomicBool>,
) {
    // Convert http:// to ws://
    let ws_url = daemon_url
        .replace("http://", "ws://")
        .replace("https://", "wss://");
    let ws_url = format!("{}/ws", ws_url.trim_end_matches('/'));

    tokio::spawn(async move {
        loop {
            match tokio_tungstenite::connect_async(&ws_url).await {
                Ok((ws_stream, _)) => {
                    connected.store(true, Ordering::Relaxed);
                    let (_write, mut read) = ws_stream.split();

                    while let Some(msg) = read.next().await {
                        match msg {
                            Ok(tokio_tungstenite::tungstenite::Message::Text(text)) => {
                                if let Some(event) = parse_daemon_event(&text) {
                                    if tx.send(event).is_err() {
                                        return; // receiver dropped
                                    }
                                }
                            }
                            Ok(tokio_tungstenite::tungstenite::Message::Close(_)) => break,
                            Err(_) => break,
                            _ => {}
                        }
                    }

                    connected.store(false, Ordering::Relaxed);
                }
                Err(_) => {
                    connected.store(false, Ordering::Relaxed);
                }
            }

            // Wait before reconnecting
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

/// Data returned from the background HTTP polling task.
enum PollResult {
    Status(Option<StatusResponse>),
    Ideas(Vec<serde_json::Value>),
    Agents(Vec<serde_json::Value>),
    History(String),
    Failures(Vec<serde_json::Value>),
    Steering(Vec<serde_json::Value>),
    MergeMode(String),
}

/// Spawn a background task that periodically polls the daemon HTTP API
/// and sends results via the channel. This never blocks the main loop.
fn spawn_http_poller(
    client: DaemonClient,
    tx: mpsc::UnboundedSender<PollResult>,
    current_view: Arc<std::sync::atomic::AtomicU8>,
) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;

            // Always poll status
            let status_result = client.get_status().await.ok();
            if tx.send(PollResult::Status(status_result)).is_err() {
                return; // receiver dropped
            }

            // View-specific data
            let view = current_view.load(Ordering::Relaxed);
            match view {
                3 => { // Ideas
                    if let Ok(ideas) = client.list_ideas().await {
                        let _ = tx.send(PollResult::Ideas(ideas));
                    }
                }
                4 => { // Registry
                    if let Ok(agents) = client.list_agents().await {
                        let _ = tx.send(PollResult::Agents(agents));
                    }
                }
                5 => { // History
                    if let Ok(text) = client.get_history("md").await {
                        let _ = tx.send(PollResult::History(text));
                    }
                }
                6 => { // Failures
                    if let Ok(failures) = client.get_failures().await {
                        let _ = tx.send(PollResult::Failures(failures));
                    }
                }
                _ => {}
            }

            // Always poll steering and merge mode (needed for action dispatch)
            if let Ok(steering) = client.get_steering().await {
                let _ = tx.send(PollResult::Steering(steering));
            }
            if let Ok(mode) = client.get_merge_mode().await {
                let _ = tx.send(PollResult::MergeMode(mode));
            }
        }
    });
}

/// Spawn a dedicated OS thread that reads terminal events and sends them
/// through an mpsc channel. This avoids all crossterm threading issues —
/// poll() and read() both happen on the same thread.
fn spawn_terminal_reader(tx: mpsc::UnboundedSender<Event>) {
    std::thread::spawn(move || {
        loop {
            // Block up to 50ms waiting for an event
            if event::poll(Duration::from_millis(50)).unwrap_or(false) {
                if let Ok(evt) = event::read() {
                    if tx.send(evt).is_err() {
                        return; // receiver dropped, TUI shutting down
                    }
                }
            }
        }
    });
}

/// The main event loop: poll terminal events and daemon status on each tick.
///
/// Returns `Some(cmd)` if a project switch was requested, or `None` if
/// the user quit normally.
async fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    client: &DaemonClient,
    mut ws_rx: mpsc::UnboundedReceiver<ActivityEvent>,
    ws_connected: Arc<AtomicBool>,
) -> anyhow::Result<Option<AppCommand>> {
    // Spawn background HTTP poller
    let (poll_tx, mut poll_rx) = mpsc::unbounded_channel::<PollResult>();
    let current_view = Arc::new(std::sync::atomic::AtomicU8::new(app.current_view.as_u8()));
    spawn_http_poller(client.clone(), poll_tx, current_view.clone());

    // Spawn dedicated terminal event reader thread
    let (term_tx, mut term_rx) = mpsc::unbounded_channel::<Event>();
    spawn_terminal_reader(term_tx);

    loop {
        // Update the current view for the poller
        current_view.store(app.current_view.as_u8(), Ordering::Relaxed);

        // Draw
        terminal.draw(|f| {
            match app.current_view {
                View::Dashboard => views::dashboard::render(f, app),
                View::WorkerDetail => views::worker_detail::render(f, app),
                View::Ideas => views::ideas::render(f, app),
                View::Registry => views::registry::render(f, app),
                View::History => views::history::render(f, app),
                View::Failures => views::failures::render(f, app),
                View::Research => views::research::render(f, app),
                View::MergeQueue => views::merge_queue::render(f, app),
            }

            // Help overlay on top of any view
            if app.help_visible {
                views::help::render_help_overlay(f);
            }
        })?;

        // All branches are non-blocking — keyboard events are never starved
        tokio::select! {
            Some(evt) = term_rx.recv() => {
                if let Event::Key(key) = evt {
                    // Only handle Press events — ignore Release/Repeat to avoid
                    // double-firing (e.g. '?' toggling help on then immediately off).
                    if key.kind != crossterm::event::KeyEventKind::Press {
                        continue;
                    }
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

                    // Dispatch any pending user actions to the daemon
                    let actions = app.drain_actions();
                    for action in actions {
                        match action {
                            UserAction::SetPriority { idea_id, priority } => {
                                let c = client.clone();
                                tokio::spawn(async move { let _ = c.set_idea_priority(&idea_id, priority).await; });
                            }
                            UserAction::DeleteIdea { idea_id } => {
                                let c = client.clone();
                                tokio::spawn(async move { let _ = c.set_idea_priority(&idea_id, -99).await; });
                            }
                            UserAction::AddIdea { title, description } => {
                                let c = client.clone();
                                tokio::spawn(async move { let _ = c.add_idea(&title, &description).await; });
                            }
                            UserAction::RetryIdea { idea_id } => {
                                let c = client.clone();
                                tokio::spawn(async move { let _ = c.retry_idea(&idea_id).await; });
                            }
                            UserAction::SetAxisWeight { axis, weight } => {
                                let c = client.clone();
                                tokio::spawn(async move { let _ = c.set_axis_weight(&axis, weight).await; });
                            }
                            UserAction::ToggleMergeMode => {
                                let new_mode = if app.merge_mode == "Auto" { "manual" } else { "auto" };
                                let c = client.clone();
                                let mode = new_mode.to_string();
                                tokio::spawn(async move { let _ = c.set_merge_mode(&mode).await; });
                            }
                            UserAction::ApproveMerge { idea_id } => {
                                let c = client.clone();
                                tokio::spawn(async move { let _ = c.approve_merge(&idea_id).await; });
                            }
                            UserAction::RejectMerge { idea_id } => {
                                let c = client.clone();
                                tokio::spawn(async move { let _ = c.reject_merge(&idea_id).await; });
                            }
                        }
                    }
                }
            }
            Some(result) = poll_rx.recv() => {
                match result {
                    PollResult::Status(Some(status)) => {
                        app.connection_ok = true;
                        app.status = Some(status);
                    }
                    PollResult::Status(None) => {
                        app.connection_ok = ws_connected.load(Ordering::Relaxed);
                    }
                    PollResult::Ideas(ideas) => { app.ideas = ideas; }
                    PollResult::Agents(agents) => { app.agents = agents; }
                    PollResult::History(text) => { app.history_text = text; }
                    PollResult::Failures(failures) => { app.failures = failures; }
                    PollResult::Steering(steering) => { app.steering = steering; }
                    PollResult::MergeMode(mode) => { app.merge_mode = mode; }
                }
            }
            Some(event) = ws_rx.recv() => {
                app.push_activity(event);
            }
        }

        if app.should_quit {
            return Ok(None);
        }
    }
}
