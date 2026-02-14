pub mod app;
pub mod client;
pub mod views;

use std::io;
use std::time::Duration;

use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::prelude::CrosstermBackend;
use ratatui::Terminal;

use app::{App, AppCommand, View};
use client::DaemonClient;

/// Run the TUI application against the given daemon URL.
///
/// This sets up the terminal, runs the main event loop, and restores
/// the terminal on exit.
pub async fn run(daemon_url: &str) -> anyhow::Result<()> {
    let client = DaemonClient::new(daemon_url);

    // Set up the terminal.
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Run the main application loop.
    let mut app = App::new();
    let result = run_loop(&mut terminal, &mut app, &client).await;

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

/// The main event loop: poll terminal events and daemon status on each tick.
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
                View::Ideas => views::ideas::render(f, app),
                View::Registry => views::registry::render(f, app),
                View::History => views::history::render(f, app),
                View::Failures => views::failures::render(f, app),
                View::Research => views::research::render(f, app),
                View::MergeQueue => views::merge_queue::render(f, app),
            }
        })?;

        // Use tokio::select to handle both terminal events and daemon polling
        tokio::select! {
            _ = poll_interval.tick() => {
                // Poll daemon status (always)
                if let Ok(status) = client.get_status().await {
                    app.status = Some(status);
                }

                // Fetch view-specific data based on current view
                match app.current_view {
                    View::Ideas => {
                        if let Ok(ideas) = client.list_ideas().await {
                            app.ideas = ideas;
                        }
                    }
                    View::Registry => {
                        if let Ok(agents) = client.list_agents().await {
                            app.agents = agents;
                        }
                    }
                    View::History => {
                        if let Ok(text) = client.get_history("md").await {
                            app.history_text = text;
                        }
                    }
                    View::Failures => {
                        if let Ok(failures) = client.get_failures().await {
                            app.failures = failures;
                        }
                    }
                    _ => {}
                }
            }
            ready = tokio::task::spawn_blocking(|| {
                event::poll(Duration::from_millis(50)).unwrap_or(false)
            }) => {
                if ready.unwrap_or(false) {
                    if let Event::Key(key) = event::read()? {
                        if let Some(cmd) = app.handle_key(key) {
                            match cmd {
                                AppCommand::Run => { let _ = client.send_run().await; }
                                AppCommand::Pause => { let _ = client.send_pause().await; }
                                AppCommand::Stop => { let _ = client.send_stop().await; }
                            }
                        }
                    }
                }
            }
        }

        if app.should_quit {
            return Ok(());
        }
    }
}
