use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Table, Row, Cell};

use crate::app::App;

// Mock anti-patterns for demonstration
const MOCK_ANTI_PATTERNS: &[(&str, usize, &[&str], &str)] = &[
    (
        "Unbounded loop without timeout",
        5,
        &["lib/worker.sh:142", "lib/orchestrator.sh:89"],
        "Add timeout guards with configurable limits",
    ),
    (
        "Missing error handling in critical path",
        3,
        &["lib/merge.sh:56", "lib/commands.sh:201"],
        "Wrap operations in error handlers with proper cleanup",
    ),
    (
        "Hardcoded paths instead of config variables",
        8,
        &["lib/utils.sh:23", "lib/init.sh:67", "lib/history.sh:103"],
        "Extract paths to configuration with validation",
    ),
];

const MOCK_RECOMMENDATIONS: &[&str] = &[
    "Implement circuit breaker pattern for external API calls",
    "Add retry logic with exponential backoff for transient failures",
    "Introduce logging middleware to capture failure context",
    "Create integration tests for error recovery scenarios",
];

/// Render the Failure Patterns Analysis view into the given frame.
pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),  // Header
            Constraint::Percentage(50), // Anti-patterns list
            Constraint::Min(0),     // Bottom section (dependency map + recommendations)
        ])
        .split(f.area());

    // Header
    render_header(f, chunks[0]);

    // Anti-patterns list (top 50%)
    render_anti_patterns(f, chunks[1]);

    // Bottom section: dependency map (left) + recommendations (right)
    let bottom_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(chunks[2]);

    render_dependency_map(f, bottom_chunks[0]);
    render_recommendations(f, bottom_chunks[1]);
}

fn render_header(f: &mut Frame, area: Rect) {
    let header = Paragraph::new(" Analyzing failure patterns from recent evolver runs")
        .style(Style::default().fg(Color::Cyan))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Failure Patterns Analysis "),
        );
    f.render_widget(header, area);
}

fn render_anti_patterns(f: &mut Frame, area: Rect) {
    let items: Vec<ListItem> = MOCK_ANTI_PATTERNS
        .iter()
        .map(|(desc, count, files, advice)| {
            let lines = vec![
                Line::from(vec![
                    Span::styled(
                        format!("⚠️  {}", desc),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(vec![
                    Span::raw("   Occurrences: "),
                    Span::styled(
                        count.to_string(),
                        Style::default().fg(Color::Red),
                    ),
                    Span::raw("  |  Files: "),
                    Span::raw(files.join(", ")),
                ]),
                Line::from(vec![
                    Span::raw("   Advice: "),
                    Span::styled(*advice, Style::default().fg(Color::Green)),
                ]),
                Line::from(""),
            ];
            ListItem::new(lines)
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Anti-Patterns Detected "),
    );

    f.render_widget(list, area);
}

fn render_dependency_map(f: &mut Frame, area: Rect) {
    let rows = vec![
        Row::new(vec![
            Cell::from("lib/worker.sh"),
            Cell::from("lib/orchestrator.sh"),
            Cell::from("7"),
        ]),
        Row::new(vec![
            Cell::from("lib/commands.sh"),
            Cell::from("lib/merge.sh"),
            Cell::from("3"),
        ]),
        Row::new(vec![
            Cell::from("lib/init.sh"),
            Cell::from("lib/utils.sh"),
            Cell::from("5"),
        ]),
    ];

    let table = Table::new(
        rows,
        [
            Constraint::Percentage(40),
            Constraint::Percentage(40),
            Constraint::Percentage(20),
        ],
    )
    .header(
        Row::new(vec![
            Cell::from("Source Module"),
            Cell::from("Affected Module"),
            Cell::from("Failures"),
        ])
        .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
    )
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Dependency Failure Map "),
    )
    .style(Style::default().fg(Color::White));

    f.render_widget(table, area);
}

fn render_recommendations(f: &mut Frame, area: Rect) {
    let items: Vec<ListItem> = MOCK_RECOMMENDATIONS
        .iter()
        .enumerate()
        .map(|(i, rec)| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{}. ", i + 1),
                    Style::default().fg(Color::Cyan),
                ),
                Span::raw(*rec),
            ]))
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Recommendations "),
    );

    f.render_widget(list, area);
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
            phase: "research".to_string(),
            generation: 5,
            active_workers: 3,
            is_running: true,
        });

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_mock_data_non_empty() {
        assert!(!MOCK_ANTI_PATTERNS.is_empty());
        assert!(!MOCK_RECOMMENDATIONS.is_empty());
    }

    #[test]
    fn test_anti_patterns_structure() {
        for (desc, count, files, advice) in MOCK_ANTI_PATTERNS {
            assert!(!desc.is_empty());
            assert!(*count > 0);
            assert!(!files.is_empty());
            assert!(!advice.is_empty());
        }
    }

    #[test]
    fn test_recommendations_structure() {
        for rec in MOCK_RECOMMENDATIONS {
            assert!(!rec.is_empty());
        }
    }
}
