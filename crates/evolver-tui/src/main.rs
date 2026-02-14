mod app;
mod client;
mod views;

use std::io;
use std::time::Duration;

use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::prelude::CrosstermBackend;
use ratatui::Terminal;

use app::{App, View};
use client::DaemonClient;

/// Default daemon URL when none is provided via CLI.
const DEFAULT_DAEMON_URL: &str = "http://127.0.0.1:3000";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Parse daemon URL from first CLI arg, or use the default.
    let daemon_url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| DEFAULT_DAEMON_URL.to_string());

    let _client = DaemonClient::new(&daemon_url);

    // Set up the terminal.
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Run the main application loop.
    let mut app = App::new();
    let result = run_loop(&mut terminal, &mut app);

    // Restore the terminal regardless of outcome.
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    if let Err(e) = result {
        eprintln!("evolver-tui error: {e:?}");
    }

    println!("evolver-tui: TUI shell initialized (daemon connection not yet active)");
    Ok(())
}

/// The main event loop: poll terminal events and render on each tick.
fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> anyhow::Result<()> {
    loop {
        // Draw
        terminal.draw(|f| {
            match app.current_view {
                View::Dashboard => views::dashboard::render(f, app),
                View::WorkerDetail => views::worker_detail::render(f, app),
                // All other views fall back to the dashboard placeholder for now.
                _ => views::dashboard::render(f, app),
            }
        })?;

        // Poll for events with a 250ms timeout (4 fps).
        if event::poll(Duration::from_millis(250))? {
            if let Event::Key(key) = event::read()? {
                app.handle_key(key);
            }
        }

        if app.should_quit {
            return Ok(());
        }
    }
}
