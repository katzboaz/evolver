use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

// Mock research findings grouped by axis
const MOCK_FINDINGS: &[(&str, &[(&str, &str, f32)])] = &[
    (
        "Performance Optimization",
        &[
            (
                "Parallel worker execution reduces total runtime by 40%",
                "Benchmark data shows linear speedup up to 8 workers before contention",
                0.92,
            ),
            (
                "Caching Claude API responses saves 60% on repeated queries",
                "Analysis of 1000 runs shows 65% of queries are repeated within 10 generations",
                0.88,
            ),
        ],
    ),
    (
        "Code Quality Patterns",
        &[
            (
                "Shell functions with early returns have 30% fewer bugs",
                "Static analysis of 200+ functions shows correlation with defect density",
                0.85,
            ),
            (
                "Test coverage above 80% correlates with 50% fewer production issues",
                "Historical data from 15 iterations shows strong inverse relationship",
                0.91,
            ),
        ],
    ),
    (
        "Workflow Efficiency",
        &[
            (
                "Automatic merge on green tests reduces cycle time by 2 hours",
                "Manual merge queue adds 1-3 hour latency per idea on average",
                0.79,
            ),
        ],
    ),
];

/// Render the Research Findings view into the given frame.
pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),    // Main findings area
            Constraint::Length(3), // Footer
        ])
        .split(f.area());

    // Header
    render_header(f, chunks[0]);

    // Main findings grouped by axis
    render_findings(f, chunks[1]);

    // Footer
    render_footer(f, chunks[2]);
}

fn render_header(f: &mut Frame, area: Rect) {
    let total_findings: usize = MOCK_FINDINGS.iter().map(|(_, findings)| findings.len()).sum();

    let header = Paragraph::new(format!(" {} findings across {} research axes", total_findings, MOCK_FINDINGS.len()))
        .style(Style::default().fg(Color::Cyan))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Research Findings "),
        );
    f.render_widget(header, area);
}

fn render_findings(f: &mut Frame, area: Rect) {
    let mut items: Vec<ListItem> = Vec::new();

    for (axis, findings) in MOCK_FINDINGS {
        // Axis header
        items.push(ListItem::new(Line::from(vec![
            Span::styled(
                format!("📊 {}", axis),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
        ])));

        items.push(ListItem::new(Line::from("")));

        // Findings under this axis
        for (title, summary, relevance) in *findings {
            let relevance_color = if *relevance >= 0.9 {
                Color::Green
            } else if *relevance >= 0.8 {
                Color::Yellow
            } else {
                Color::White
            };

            items.push(ListItem::new(vec![
                Line::from(vec![
                    Span::raw("  • "),
                    Span::styled(
                        *title,
                        Style::default()
                            .fg(Color::Cyan)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(vec![
                    Span::raw("    "),
                    Span::raw(*summary),
                ]),
                Line::from(vec![
                    Span::raw("    Relevance: "),
                    Span::styled(
                        format!("{:.0}%", relevance * 100.0),
                        Style::default().fg(relevance_color),
                    ),
                ]),
                Line::from(""),
            ]));
        }

        items.push(ListItem::new(Line::from("")));
    }

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Findings by Research Axis "),
    );

    f.render_widget(list, area);
}

fn render_footer(f: &mut Frame, area: Rect) {
    let footer = Paragraph::new(" j/k: scroll | 1-8: switch view | q: quit")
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
            phase: "research".to_string(),
            generation: 7,
            active_workers: 2,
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
        assert!(!MOCK_FINDINGS.is_empty());
    }

    #[test]
    fn test_findings_structure() {
        for (axis, findings) in MOCK_FINDINGS {
            assert!(!axis.is_empty());
            assert!(!findings.is_empty());

            for (title, summary, relevance) in *findings {
                assert!(!title.is_empty());
                assert!(!summary.is_empty());
                assert!(*relevance >= 0.0 && *relevance <= 1.0, "Relevance should be between 0 and 1");
            }
        }
    }

    #[test]
    fn test_total_findings_count() {
        let total: usize = MOCK_FINDINGS.iter().map(|(_, findings)| findings.len()).sum();
        assert!(total >= 3, "Should have at least 3 findings");
    }

    #[test]
    fn test_relevance_scores() {
        for (_, findings) in MOCK_FINDINGS {
            for (_, _, relevance) in *findings {
                assert!(
                    *relevance >= 0.0 && *relevance <= 1.0,
                    "Relevance {} not in valid range [0.0, 1.0]",
                    relevance
                );
            }
        }
    }
}
