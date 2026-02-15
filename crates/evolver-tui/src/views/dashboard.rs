use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::{App, EventLevel};

/// Render the dashboard view into the given frame.
pub fn render(f: &mut Frame, app: &App) {
    // Extract status information
    let phase = app
        .status
        .as_ref()
        .map(|s| s.phase.as_str())
        .unwrap_or("disconnected");

    let generation = app.status.as_ref().map(|s| s.generation).unwrap_or(0);

    let worker_count = app
        .status
        .as_ref()
        .map(|s| s.worker_count())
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
    render_header(f, main_chunks[0], phase, generation, is_running, app);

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
    render_workers_panel(f, top_chunks[0], worker_count);

    // Render statistics panel
    render_stats_panel(f, top_chunks[1], app);

    // Render activity log
    render_activity_log(f, body_chunks[1], app);

    // Render footer
    render_footer(f, main_chunks[2], app);
}

/// Compute elapsed time string from an RFC 3339 `started_at` timestamp.
fn compute_elapsed(started_at: Option<&str>) -> String {
    let Some(s) = started_at else {
        return "--:--:--".to_string();
    };
    let Ok(start) = chrono::DateTime::parse_from_rfc3339(s) else {
        return "--:--:--".to_string();
    };
    let elapsed = chrono::Utc::now().signed_duration_since(start);
    let total_secs = elapsed.num_seconds().max(0);
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{:02}:{:02}:{:02}", h, m, s)
}

/// Render the header bar with project name, generation, phase, elapsed time, and connection indicator
fn render_header(f: &mut Frame, area: Rect, phase: &str, generation: u32, is_running: bool, app: &App) {
    let status_color = if is_running { Color::Green } else { Color::Red };
    let status_text = if is_running { "RUNNING" } else { "STOPPED" };

    let elapsed = compute_elapsed(
        app.status
            .as_ref()
            .and_then(|s| s.started_at.as_deref()),
    );

    let conn_color = if app.connection_ok { Color::Green } else { Color::Red };
    let conn_text = if app.connection_ok { "connected" } else { "disconnected" };

    let project_label = if app.project_name.is_empty() {
        "evolver-rs".to_string()
    } else {
        app.project_name.clone()
    };

    let project_indicator = if app.project_count > 1 {
        format!(" [{}/{}]", app.project_index, app.project_count)
    } else {
        String::new()
    };

    let mut spans = vec![
        Span::styled(format!(" {} ", project_label), Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
        Span::styled(project_indicator, Style::default().fg(Color::DarkGray)),
        Span::raw("| "),
        Span::styled(format!("Gen {}", generation), Style::default().fg(Color::Yellow)),
        Span::raw(" | "),
        Span::styled(phase, Style::default().fg(Color::Magenta)),
        Span::raw(" | "),
        Span::styled(status_text, Style::default().fg(status_color).add_modifier(Modifier::BOLD)),
        Span::raw(" | "),
        Span::styled(elapsed, Style::default().fg(Color::Gray)),
        Span::raw(" | "),
        Span::styled(conn_text, Style::default().fg(conn_color)),
    ];

    // Show merge mode badge when in Manual mode
    if app.merge_mode == "Manual" {
        let pending_count = app
            .ideas
            .iter()
            .filter(|i| i.get("status").and_then(|s| s.as_str()) == Some("MergePending"))
            .count();
        spans.push(Span::raw(" | "));
        spans.push(Span::styled(
            format!("MANUAL ({} pending)", pending_count),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let header_text = Line::from(spans);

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

/// Render the statistics panel showing real stats from daemon state
fn render_stats_panel(f: &mut Frame, area: Rect, app: &App) {
    let generation = app.status.as_ref().map(|s| s.generation).unwrap_or(0);
    let merged = app.status.as_ref().map(|s| s.total_ideas_merged).unwrap_or(0);
    let failed = app.status.as_ref().map(|s| s.total_ideas_failed).unwrap_or(0);
    let cost = app.status.as_ref().map(|s| s.total_cost_usd).unwrap_or(0.0);
    let total = merged + failed;
    let success_rate = if total > 0 {
        (merged as f64 / total as f64) * 100.0
    } else {
        0.0
    };

    let all_stats = [
        format!("Generations: {}", generation),
        format!("Merged: {}", merged),
        format!("Failed: {}", failed),
        format!("Success Rate: {:.1}%", success_rate),
        format!("Cost: ${:.2}", cost),
    ];

    let all_items: Vec<ListItem> = all_stats
        .iter()
        .map(|s| ListItem::new(s.as_str()))
        .collect();

    let all_list = List::new(all_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Stats (Gen {}) ", generation))
                .style(Style::default().fg(Color::Cyan)),
        );

    f.render_widget(all_list, area);
}

/// Render the activity log showing recent events from the WebSocket
fn render_activity_log(f: &mut Frame, area: Rect, app: &App) {
    if app.activity_log.is_empty() {
        let empty = Paragraph::new(" Waiting for events...")
            .style(Style::default().fg(Color::DarkGray))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Recent Activity "),
            );
        f.render_widget(empty, area);
        return;
    }

    let items: Vec<ListItem> = app
        .activity_log
        .iter()
        .rev()
        .map(|evt| {
            let color = match evt.level {
                EventLevel::Info => Color::Gray,
                EventLevel::Success => Color::Green,
                EventLevel::Warning => Color::Yellow,
                EventLevel::Error => Color::Red,
            };
            let line = format!("[{}] {}", evt.timestamp, evt.message);
            ListItem::new(line).style(Style::default().fg(color))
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
fn render_footer(f: &mut Frame, area: Rect, app: &App) {
    let mut footer_spans = vec![
        Span::styled(" 1-8", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(": views | "),
        Span::styled("jk", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
        Span::raw(": scroll | "),
    ];

    if app.project_count > 1 {
        footer_spans.push(Span::styled("Tab", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)));
        footer_spans.push(Span::raw(": switch project | "));
    }

    footer_spans.extend([
        Span::styled("r", Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)),
        Span::raw(": run | "),
        Span::styled("p", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
        Span::raw(": pause | "),
        Span::styled("s", Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)),
        Span::raw(": stop | "),
        Span::styled("?", Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD)),
        Span::raw(": help | "),
        Span::styled("q", Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD)),
        Span::raw(": quit "),
    ]);

    let footer_text = Line::from(footer_spans);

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
            active_workers: vec![],
            is_running: true,
            ..Default::default()
        });

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_with_zero_active_workers() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = Some(crate::client::StatusResponse {
            phase: "idle".to_string(),
            generation: 0,
            active_workers: vec![],
            is_running: false,
            ..Default::default()
        });

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_compute_elapsed_none() {
        assert_eq!(compute_elapsed(None), "--:--:--");
    }

    #[test]
    fn test_compute_elapsed_invalid() {
        assert_eq!(compute_elapsed(Some("not-a-date")), "--:--:--");
    }

    #[test]
    fn test_compute_elapsed_valid() {
        // Use a timestamp 1 hour ago
        let past = chrono::Utc::now() - chrono::Duration::hours(1);
        let ts = past.to_rfc3339();
        let result = compute_elapsed(Some(&ts));
        // Should be approximately "01:00:00" (give or take a second)
        assert!(result.starts_with("01:00:0"), "Expected ~01:00:00, got {}", result);
    }
}
