use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

/// Generate mock activity log entries
fn get_mock_activity() -> Vec<String> {
    vec![
        "[13:42:15] worker-1 (explore): Started testing idea-127".to_string(),
        "[13:42:03] worker-2 (exploit): Test passed for idea-124".to_string(),
        "[13:41:58] System: Merged successful change from worker-2".to_string(),
        "[13:41:45] worker-3 (explore): Generated 3 new ideas".to_string(),
        "[13:41:32] worker-1 (explore): Test failed for idea-123".to_string(),
        "[13:41:20] System: Generation 42 started".to_string(),
        "[13:41:05] worker-4 (explore): Analyzing test failure".to_string(),
        "[13:40:58] worker-2 (exploit): Started testing idea-124".to_string(),
        "[13:40:42] System: 2 changes in merge queue".to_string(),
        "[13:40:30] worker-1 (explore): Generated new idea-127".to_string(),
    ]
}

/// Render the dashboard view into the given frame.
pub fn render(f: &mut Frame, app: &App) {
    // Extract status information
    let phase = app
        .status
        .as_ref()
        .map(|s| s.phase.as_str())
        .unwrap_or("disconnected");

    let generation = app.status.as_ref().map(|s| s.generation).unwrap_or(0);

    let active_workers = app
        .status
        .as_ref()
        .map(|s| s.active_workers)
        .unwrap_or(0);

    let is_running = app.status.as_ref().map(|s| s.is_running).unwrap_or(false);

    // Main layout: Header | Body | Footer
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),     // Body
            Constraint::Length(3),  // Footer
        ])
        .split(f.area());

    // Render header
    render_header(f, main_chunks[0], phase, generation, is_running);

    // Split body into top and bottom sections
    let body_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(60), // Workers + Stats
            Constraint::Percentage(40), // Activity log
        ])
        .split(main_chunks[1]);

    // Split top section into workers (left) and stats (right)
    let top_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(60), // Workers
            Constraint::Percentage(40), // Stats
        ])
        .split(body_chunks[0]);

    // Render workers panel
    render_workers_panel(f, top_chunks[0], active_workers);

    // Render statistics panel
    render_stats_panel(f, top_chunks[1], generation);

    // Render activity log
    render_activity_log(f, body_chunks[1]);

    // Render footer
    render_footer(f, main_chunks[2]);
}

/// Render the header bar with project name, generation, phase, and elapsed time
fn render_header(f: &mut Frame, area: Rect, phase: &str, generation: u32, is_running: bool) {
    let status_color = if is_running { Color::Green } else { Color::Red };
    let status_text = if is_running { "RUNNING" } else { "STOPPED" };

    // Mock elapsed time
    let elapsed = "00:15:32";

    let header_text = Line::from(vec![
        Span::styled(" evolver-rs ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
        Span::raw("│ "),
        Span::styled(format!("Gen {}", generation), Style::default().fg(Color::Yellow)),
        Span::raw(" │ "),
        Span::styled(phase, Style::default().fg(Color::Magenta)),
        Span::raw(" │ "),
        Span::styled(status_text, Style::default().fg(status_color).add_modifier(Modifier::BOLD)),
        Span::raw(" │ "),
        Span::styled(format!("⏱ {}", elapsed), Style::default().fg(Color::Gray)),
    ]);

    let header = Paragraph::new(header_text)
        .block(Block::default().borders(Borders::ALL));

    f.render_widget(header, area);
}

/// Render the workers panel showing active worker count from daemon status
fn render_workers_panel(f: &mut Frame, area: Rect, active_count: usize) {
    let text = if active_count == 0 {
        Line::from(Span::styled(
            " No active workers",
            Style::default().fg(Color::Gray),
        ))
    } else {
        let color = Color::Green;
        Line::from(vec![
            Span::styled(" ● ", Style::default().fg(color)),
            Span::styled(
                format!("{} active worker{}", active_count, if active_count == 1 { "" } else { "s" }),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            ),
        ])
    };

    let panel = Paragraph::new(text).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Active Workers "),
    );
    f.render_widget(panel, area);
}

/// Render the statistics panel showing current generation and all-time stats
fn render_stats_panel(f: &mut Frame, area: Rect, generation: u32) {
    // Split into current gen stats (top) and all-time stats (bottom)
    let stats_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    // Current generation stats (mock data)
    let gen_stats = vec![
        format!("Ideas Proposed: {}", 127),
        format!("Ideas Selected: {}", 8),
        format!("Tests Passed: {}", 5),
        format!("Tests Failed: {}", 3),
        format!("Cost: ${:.2}", 0.42),
    ];

    let gen_items: Vec<ListItem> = gen_stats
        .iter()
        .map(|s| ListItem::new(s.as_str()))
        .collect();

    let gen_list = List::new(gen_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Generation {} ", generation))
                .style(Style::default().fg(Color::Yellow)),
        );

    f.render_widget(gen_list, stats_chunks[0]);

    // All-time aggregate stats (mock data)
    let all_stats = vec![
        format!("Total Generations: {}", generation),
        format!("Total Ideas: {}", 5234),
        format!("Success Rate: {:.1}%", 62.3),
        format!("Failures: {}", 1973),
        format!("Total Cost: ${:.2}", 127.58),
    ];

    let all_items: Vec<ListItem> = all_stats
        .iter()
        .map(|s| ListItem::new(s.as_str()))
        .collect();

    let all_list = List::new(all_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" All Time ")
                .style(Style::default().fg(Color::Cyan)),
        );

    f.render_widget(all_list, stats_chunks[1]);
}

/// Render the activity log showing recent events
fn render_activity_log(f: &mut Frame, area: Rect) {
    let activity = get_mock_activity();

    let items: Vec<ListItem> = activity
        .iter()
        .map(|line| {
            let style = if line.contains("failed") || line.contains("Failed") {
                Style::default().fg(Color::Red)
            } else if line.contains("passed") || line.contains("Merged") {
                Style::default().fg(Color::Green)
            } else if line.contains("System:") {
                Style::default().fg(Color::Cyan)
            } else {
                Style::default().fg(Color::Gray)
            };
            ListItem::new(line.as_str()).style(style)
        })
        .collect();

    let log_list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Recent Activity "),
        );

    f.render_widget(log_list, area);
}

/// Render the footer with keyboard hints
fn render_footer(f: &mut Frame, area: Rect) {
    let footer_text = Line::from(vec![
        Span::styled(" 1-8", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(": views │ "),
        Span::styled("r", Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)),
        Span::raw(": run │ "),
        Span::styled("p", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(": pause │ "),
        Span::styled("s", Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)),
        Span::raw(": stop │ "),
        Span::styled("q", Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD)),
        Span::raw(": quit "),
    ]);

    let footer = Paragraph::new(footer_text)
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
    fn test_render_doesnt_panic_with_small_terminal() {
        let backend = TestBackend::new(40, 20);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_doesnt_panic_with_large_terminal() {
        let backend = TestBackend::new(200, 60);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_doesnt_panic_with_narrow_terminal() {
        let backend = TestBackend::new(30, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_with_none_status() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();
        assert!(app.status.is_none());

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_with_some_status() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = Some(crate::client::StatusResponse {
            phase: "explore".to_string(),
            generation: 42,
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
    fn test_get_mock_activity_has_entries() {
        let activity = get_mock_activity();
        assert!(!activity.is_empty());
        assert!(activity.len() >= 10);
    }

    #[test]
    fn test_render_with_zero_active_workers() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = Some(crate::client::StatusResponse {
            phase: "idle".to_string(),
            generation: 0,
            active_workers: 0,
            is_running: false,
        });

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }
}
