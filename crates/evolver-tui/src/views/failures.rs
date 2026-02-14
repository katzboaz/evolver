use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

/// Render the Failure Records view into the given frame.
pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),    // Failure records list
        ])
        .split(f.area());

    // Header
    let header = Paragraph::new(format!(
        " {} failure record(s)",
        app.failures.len()
    ))
    .style(Style::default().fg(Color::Cyan))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Failure Records "),
    );
    f.render_widget(header, chunks[0]);

    // Failure records list
    if app.failures.is_empty() {
        let empty = Paragraph::new(" No failure records")
            .style(Style::default().fg(Color::DarkGray))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Records "),
            );
        f.render_widget(empty, chunks[1]);
    } else {
        let items: Vec<ListItem> = app
            .failures
            .iter()
            .map(|failure| {
                let idea_id = failure["idea_id"].as_str().unwrap_or("unknown");
                let reason = failure["reason"].as_str().unwrap_or("unknown");
                let details = failure["details"].as_str().unwrap_or("");
                let created_at = failure["created_at"].as_str().unwrap_or("");

                let lines = vec![
                    Line::from(vec![
                        Span::styled(
                            format!("Idea: {}", idea_id),
                            Style::default()
                                .fg(Color::Yellow)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::raw("  "),
                        Span::styled(created_at, Style::default().fg(Color::DarkGray)),
                    ]),
                    Line::from(vec![
                        Span::raw("  Reason: "),
                        Span::styled(reason, Style::default().fg(Color::Red)),
                    ]),
                    Line::from(vec![
                        Span::raw("  Details: "),
                        Span::raw(details),
                    ]),
                    Line::from(""),
                ];
                ListItem::new(lines)
            })
            .collect();

        let list = List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Records "),
        );
        f.render_widget(list, chunks[1]);
    }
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
    fn test_render_with_failures() {
        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.failures = vec![
            serde_json::json!({
                "idea_id": "abc-123",
                "reason": "test_failure",
                "details": "Tests did not pass",
                "created_at": "2026-01-15T10:00:00Z"
            }),
            serde_json::json!({
                "idea_id": "def-456",
                "reason": "merge_conflict",
                "details": "Could not auto-merge",
                "created_at": "2026-01-15T11:00:00Z"
            }),
        ];

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_empty_failures() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();
        assert!(app.failures.is_empty());

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }
}
