use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Sparkline, Table, Wrap};

use crate::app::App;

/// Generation history data structure.
#[derive(Debug, Clone)]
pub struct GenerationRecord {
    pub gen: u32,
    pub date: &'static str,
    pub successes: u32,
    pub failures: u32,
    pub cost: f64,
}

impl GenerationRecord {
    /// Calculate the success ratio (successes / total attempts).
    pub fn success_ratio(&self) -> f64 {
        let total = self.successes + self.failures;
        if total == 0 {
            0.0
        } else {
            (self.successes as f64 / total as f64) * 100.0
        }
    }
}

/// Mock generation history data for demonstration.
const GENERATION_HISTORY: &[GenerationRecord] = &[
    GenerationRecord {
        gen: 1,
        date: "2026-02-10",
        successes: 12,
        failures: 8,
        cost: 2.45,
    },
    GenerationRecord {
        gen: 2,
        date: "2026-02-11",
        successes: 15,
        failures: 5,
        cost: 3.12,
    },
    GenerationRecord {
        gen: 3,
        date: "2026-02-12",
        successes: 18,
        failures: 4,
        cost: 3.87,
    },
    GenerationRecord {
        gen: 4,
        date: "2026-02-13",
        successes: 16,
        failures: 6,
        cost: 3.55,
    },
    GenerationRecord {
        gen: 5,
        date: "2026-02-13",
        successes: 20,
        failures: 3,
        cost: 4.21,
    },
    GenerationRecord {
        gen: 6,
        date: "2026-02-14",
        successes: 22,
        failures: 2,
        cost: 4.78,
    },
    GenerationRecord {
        gen: 7,
        date: "2026-02-14",
        successes: 19,
        failures: 5,
        cost: 4.05,
    },
];

/// Render real history text from the daemon in a simple scrollable view.
fn render_real_history(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),    // Content
            Constraint::Length(3), // Footer
        ])
        .split(f.area());

    let header = Paragraph::new(" Generation History (live)")
        .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" History "),
        );
    f.render_widget(header, chunks[0]);

    let content = Paragraph::new(app.history_text.as_str())
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" History Report "),
        )
        .wrap(Wrap { trim: false })
        .scroll((app.scroll_offset.min(u16::MAX as usize) as u16, 0));
    f.render_widget(content, chunks[1]);

    let footer = Paragraph::new(" j/k: scroll | 1-8: switch view | q: quit ")
        .style(Style::default().fg(Color::DarkGray))
        .block(Block::default().borders(Borders::ALL));
    f.render_widget(footer, chunks[2]);
}

/// Render the generation history view into the given frame.
///
/// If `app.history_text` is non-empty, renders the real history text from the daemon.
/// Otherwise, falls back to mock data for demonstration.
pub fn render(f: &mut Frame, app: &App) {
    let use_real = !app.history_text.is_empty();

    if use_real {
        render_real_history(f, app);
        return;
    }

    let total_generations = GENERATION_HISTORY.len();

    // Main layout: header, table, sparkline panel, footer
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),  // Header
            Constraint::Min(10),    // Table
            Constraint::Length(8),  // Sparkline/trends panel
            Constraint::Length(3),  // Footer
        ])
        .split(f.area());

    // ===========================================================================
    // Header
    // ===========================================================================
    let header_text = format!(" Generation History | Total Generations: {}", total_generations);
    let header = Paragraph::new(header_text)
        .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" History "),
        );
    f.render_widget(header, chunks[0]);

    // ===========================================================================
    // Generation Table
    // ===========================================================================
    let table_header = Row::new(vec![
        Cell::from("Gen #").style(Style::default().add_modifier(Modifier::BOLD)),
        Cell::from("Date").style(Style::default().add_modifier(Modifier::BOLD)),
        Cell::from("Success").style(Style::default().add_modifier(Modifier::BOLD)),
        Cell::from("Fail").style(Style::default().add_modifier(Modifier::BOLD)),
        Cell::from("Cost ($)").style(Style::default().add_modifier(Modifier::BOLD)),
        Cell::from("Success %").style(Style::default().add_modifier(Modifier::BOLD)),
    ])
    .style(Style::default().fg(Color::Yellow));

    let table_rows: Vec<Row> = GENERATION_HISTORY
        .iter()
        .map(|record| {
            let success_ratio = record.success_ratio();
            let ratio_style = if success_ratio >= 75.0 {
                Style::default().fg(Color::Green)
            } else if success_ratio >= 50.0 {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default().fg(Color::Red)
            };

            Row::new(vec![
                Cell::from(format!("{}", record.gen)),
                Cell::from(record.date),
                Cell::from(format!("{}", record.successes)),
                Cell::from(format!("{}", record.failures)),
                Cell::from(format!("{:.2}", record.cost)),
                Cell::from(format!("{:.1}%", success_ratio)).style(ratio_style),
            ])
        })
        .collect();

    let table = Table::new(
        table_rows,
        [
            Constraint::Length(6),  // Gen #
            Constraint::Length(12), // Date
            Constraint::Length(9),  // Success
            Constraint::Length(6),  // Fail
            Constraint::Length(10), // Cost
            Constraint::Length(12), // Success %
        ],
    )
    .header(table_header)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Generations "),
    );

    f.render_widget(table, chunks[1]);

    // ===========================================================================
    // Sparkline/Trends Panel
    // ===========================================================================
    let sparkline_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(4), Constraint::Length(4)])
        .split(chunks[2]);

    // Success rate trend data
    let success_rates: Vec<u64> = GENERATION_HISTORY
        .iter()
        .map(|r| r.success_ratio() as u64)
        .collect();

    let sparkline = Sparkline::default()
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Success Rate Trend (%) "),
        )
        .data(&success_rates)
        .style(Style::default().fg(Color::Green));

    f.render_widget(sparkline, sparkline_chunks[0]);

    // Cost trend data
    let costs: Vec<u64> = GENERATION_HISTORY
        .iter()
        .map(|r| (r.cost * 100.0) as u64) // Scale up for better visualization
        .collect();

    let cost_sparkline = Sparkline::default()
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Cost Trend ($) "),
        )
        .data(&costs)
        .style(Style::default().fg(Color::Yellow));

    f.render_widget(cost_sparkline, sparkline_chunks[1]);

    // ===========================================================================
    // Footer
    // ===========================================================================
    let footer = Paragraph::new(" j/k: scroll | Enter: expand generation | Esc: back ")
        .style(Style::default().fg(Color::DarkGray))
        .block(Block::default().borders(Borders::ALL));

    f.render_widget(footer, chunks[3]);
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
    fn test_generation_record_success_ratio() {
        let record = GenerationRecord {
            gen: 1,
            date: "2026-02-10",
            successes: 15,
            failures: 5,
            cost: 2.5,
        };
        assert_eq!(record.success_ratio(), 75.0);

        let record_no_attempts = GenerationRecord {
            gen: 2,
            date: "2026-02-11",
            successes: 0,
            failures: 0,
            cost: 0.0,
        };
        assert_eq!(record_no_attempts.success_ratio(), 0.0);
    }

    #[test]
    fn test_render_does_not_panic() {
        // Create a test backend with minimal size
        let backend = TestBackend::new(80, 30);
        let mut terminal = Terminal::new(backend).unwrap();

        // Create a test app
        let app = App::new();

        // Render should not panic
        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_generation_history_has_data() {
        assert!(GENERATION_HISTORY.len() >= 5);
        assert!(GENERATION_HISTORY.len() <= 8);
    }

    #[test]
    fn test_generation_history_ordering() {
        for i in 1..GENERATION_HISTORY.len() {
            assert!(GENERATION_HISTORY[i].gen > GENERATION_HISTORY[i - 1].gen);
        }
    }

    #[test]
    fn test_render_with_status() {
        let backend = TestBackend::new(100, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        // Simulate having status from daemon
        app.status = Some(crate::client::StatusResponse {
            phase: "running".to_string(),
            generation: 8,
            active_workers: 4,
            is_running: true,
            ..Default::default()
        });

        // Should render without panic even with status data
        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_with_real_history_text() {
        let backend = TestBackend::new(100, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.history_text = "# Generation History\n\nGen 1: 12 successes, 8 failures\nGen 2: 15 successes, 5 failures\n".to_string();

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_empty_history_falls_back_to_mock() {
        let backend = TestBackend::new(100, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();
        assert!(app.history_text.is_empty());

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }
}
