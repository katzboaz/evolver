use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::app::App;

/// Render the Merge Queue view into the given frame.
pub fn render(f: &mut Frame, _app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),    // Content
            Constraint::Length(3), // Footer
        ])
        .split(f.area());

    // Header
    let header = Paragraph::new(" Merge Queue")
        .style(Style::default().fg(Color::Cyan))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Merge Queue "),
        );
    f.render_widget(header, chunks[0]);

    // Content - informational message
    let content = Paragraph::new(
        " No data available\n\n Merge queue is populated during execution phase.\n Ideas that pass validation are queued here for merging into the main branch."
    )
    .style(Style::default().fg(Color::DarkGray))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Queue "),
    );
    f.render_widget(content, chunks[1]);

    // Footer
    let footer = Paragraph::new(" j/k: scroll | 1-8: switch view | q: quit")
        .style(Style::default().fg(Color::DarkGray))
        .block(Block::default().borders(Borders::ALL));
    f.render_widget(footer, chunks[2]);
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn test_render_does_not_panic() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_with_status() {
        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = Some(crate::client::StatusResponse {
            phase: "merge".to_string(),
            generation: 10,
            active_workers: 0,
            is_running: false,
            ..Default::default()
        });

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }
}
