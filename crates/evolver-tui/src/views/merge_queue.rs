use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

// Mock queue items: (idea_title, branch_name, test_passed)
const MOCK_QUEUE_ITEMS: &[(&str, &str, bool)] = &[
    (
        "Add timeout guards to worker loops",
        "feature/worker-timeout-guards",
        true,
    ),
    (
        "Implement circuit breaker for Claude API",
        "feature/circuit-breaker",
        false,
    ),
    (
        "Extract hardcoded paths to config",
        "refactor/config-paths",
        true,
    ),
];

/// Render the Merge Queue view into the given frame.
pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),  // Header
            Constraint::Min(0),     // Main area
            Constraint::Length(3),  // Footer
        ])
        .split(f.area());

    // Header
    render_header(f, chunks[0]);

    // Main area: queue list (left 60%) + diff preview (right 40%)
    let main_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(chunks[1]);

    render_queue_list(f, main_chunks[0]);
    render_diff_preview(f, main_chunks[1]);

    // Footer
    render_footer(f, chunks[2]);
}

fn render_header(f: &mut Frame, area: Rect) {
    let pending_count = MOCK_QUEUE_ITEMS.len();
    let passed_count = MOCK_QUEUE_ITEMS.iter().filter(|(_, _, passed)| *passed).count();

    let header = Paragraph::new(format!(
        " {} items pending | {} passed tests | {} failed tests",
        pending_count,
        passed_count,
        pending_count - passed_count
    ))
    .style(Style::default().fg(Color::Cyan))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Merge Queue "),
    );
    f.render_widget(header, area);
}

fn render_queue_list(f: &mut Frame, area: Rect) {
    let items: Vec<ListItem> = MOCK_QUEUE_ITEMS
        .iter()
        .enumerate()
        .map(|(i, (title, branch, passed))| {
            let status_icon = if *passed { "✅" } else { "❌" };
            let status_color = if *passed { Color::Green } else { Color::Red };

            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(
                        format!("{}. ", i + 1),
                        Style::default().fg(Color::DarkGray),
                    ),
                    Span::styled(
                        status_icon,
                        Style::default().fg(status_color),
                    ),
                    Span::raw("  "),
                    Span::styled(
                        *title,
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(vec![
                    Span::raw("   Branch: "),
                    Span::styled(*branch, Style::default().fg(Color::Yellow)),
                ]),
                Line::from(""),
            ])
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Queue Items "),
    );

    f.render_widget(list, area);
}

fn render_diff_preview(f: &mut Frame, area: Rect) {
    let preview_text = vec![
        Line::from(Span::styled(
            " Select item to preview diff",
            Style::default().fg(Color::DarkGray),
        )),
        Line::from(""),
        Line::from(Span::raw(" Placeholder for file changes:")),
        Line::from(""),
        Line::from(Span::styled(" + Added lines", Style::default().fg(Color::Green))),
        Line::from(Span::styled(" - Removed lines", Style::default().fg(Color::Red))),
        Line::from(Span::raw("   Context lines")),
    ];

    let paragraph = Paragraph::new(preview_text).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Diff Preview "),
    );

    f.render_widget(paragraph, area);
}

fn render_footer(f: &mut Frame, area: Rect) {
    let footer = Paragraph::new(" j/k: scroll | m: merge | d: discard | Enter: preview | Esc: back")
        .style(Style::default().fg(Color::DarkGray))
        .block(Block::default().borders(Borders::ALL));

    f.render_widget(footer, area);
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
        });

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_mock_data_non_empty() {
        assert!(!MOCK_QUEUE_ITEMS.is_empty());
    }

    #[test]
    fn test_queue_items_structure() {
        for (title, branch, _passed) in MOCK_QUEUE_ITEMS {
            assert!(!title.is_empty());
            assert!(!branch.is_empty());
            assert!(branch.starts_with("feature/") || branch.starts_with("refactor/"));
        }
    }

    #[test]
    fn test_passed_failed_count() {
        let passed = MOCK_QUEUE_ITEMS.iter().filter(|(_, _, p)| *p).count();
        let failed = MOCK_QUEUE_ITEMS.iter().filter(|(_, _, p)| !*p).count();
        assert_eq!(passed + failed, MOCK_QUEUE_ITEMS.len());
    }
}
