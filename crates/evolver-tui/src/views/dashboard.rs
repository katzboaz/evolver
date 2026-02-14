use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Gauge, List, ListItem, Paragraph};

use crate::app::App;

/// Mock worker data for display when daemon is not connected
#[derive(Debug, Clone)]
struct WorkerInfo {
    name: String,
    status: WorkerStatus,
    progress: u16,
    strategy: WorkerStrategy,
}

#[derive(Debug, Clone, PartialEq)]
enum WorkerStatus {
    Active,
    Idle,
    Testing,
    Failed,
}

#[derive(Debug, Clone)]
enum WorkerStrategy {
    Explore,
    Exploit,
}

impl WorkerStatus {
    fn color(&self) -> Color {
        match self {
            WorkerStatus::Active => Color::Green,
            WorkerStatus::Idle => Color::Gray,
            WorkerStatus::Testing => Color::Yellow,
            WorkerStatus::Failed => Color::Red,
        }
    }

    fn symbol(&self) -> &'static str {
        match self {
            WorkerStatus::Active => "●",
            WorkerStatus::Idle => "○",
            WorkerStatus::Testing => "◐",
            WorkerStatus::Failed => "✗",
        }
    }
}

/// Generate mock worker data for display
fn get_mock_workers(active_count: usize) -> Vec<WorkerInfo> {
    let mut workers = Vec::new();
    let statuses = [
        WorkerStatus::Active,
        WorkerStatus::Testing,
        WorkerStatus::Active,
        WorkerStatus::Idle,
    ];
    let strategies = [
        WorkerStrategy::Explore,
        WorkerStrategy::Exploit,
        WorkerStrategy::Explore,
        WorkerStrategy::Explore,
    ];

    for i in 0..4 {
        let status = if i < active_count {
            statuses[i % statuses.len()].clone()
        } else {
            WorkerStatus::Idle
        };

        let progress = if status == WorkerStatus::Idle {
            0
        } else {
            ((i * 23 + 15) % 100) as u16
        };

        workers.push(WorkerInfo {
            name: format!("worker-{}", i + 1),
            status,
            progress,
            strategy: strategies[i % strategies.len()].clone(),
        });
    }
    workers
}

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

/// Render the workers panel showing active worker status with progress bars
fn render_workers_panel(f: &mut Frame, area: Rect, active_count: usize) {
    let workers = get_mock_workers(active_count);

    // Create a layout for each worker (one row per worker)
    let worker_height = 3; // Each worker takes 3 lines
    let max_workers = ((area.height.saturating_sub(2)) / worker_height).min(4);

    let mut constraints = vec![];
    for _ in 0..max_workers {
        constraints.push(Constraint::Length(worker_height));
    }
    if constraints.is_empty() {
        constraints.push(Constraint::Min(0));
    }

    let worker_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(Block::default()
            .borders(Borders::ALL)
            .title(" Active Workers ")
            .inner(area));

    // Render each worker
    for (i, worker) in workers.iter().take(max_workers as usize).enumerate() {
        let strategy_tag = match worker.strategy {
            WorkerStrategy::Explore => Span::styled("[EXPLORE]", Style::default().fg(Color::Blue)),
            WorkerStrategy::Exploit => Span::styled("[EXPLOIT]", Style::default().fg(Color::Green)),
        };

        let status_symbol = Span::styled(
            worker.status.symbol(),
            Style::default().fg(worker.status.color()),
        );

        let worker_name = Span::styled(
            format!(" {}", worker.name),
            Style::default().fg(Color::White),
        );

        let label_line = Line::from(vec![status_symbol, worker_name, Span::raw(" "), strategy_tag]);

        let gauge = Gauge::default()
            .block(Block::default())
            .gauge_style(Style::default().fg(worker.status.color()))
            .ratio(worker.progress as f64 / 100.0)
            .label(format!("{}%", worker.progress));

        // Create a mini-layout for this worker
        let inner_chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Length(1)])
            .split(worker_chunks[i]);

        f.render_widget(Paragraph::new(label_line), inner_chunks[0]);
        f.render_widget(gauge, inner_chunks[1]);
    }

    // Render the outer block
    let outer_block = Block::default()
        .borders(Borders::ALL)
        .title(" Active Workers ");
    f.render_widget(outer_block, area);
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
    fn test_worker_status_colors() {
        assert_eq!(WorkerStatus::Active.color(), Color::Green);
        assert_eq!(WorkerStatus::Idle.color(), Color::Gray);
        assert_eq!(WorkerStatus::Testing.color(), Color::Yellow);
        assert_eq!(WorkerStatus::Failed.color(), Color::Red);
    }

    #[test]
    fn test_worker_status_symbols() {
        assert_eq!(WorkerStatus::Active.symbol(), "●");
        assert_eq!(WorkerStatus::Idle.symbol(), "○");
        assert_eq!(WorkerStatus::Testing.symbol(), "◐");
        assert_eq!(WorkerStatus::Failed.symbol(), "✗");
    }

    #[test]
    fn test_get_mock_workers_count() {
        let workers = get_mock_workers(2);
        assert_eq!(workers.len(), 4);
    }

    #[test]
    fn test_get_mock_workers_active_count() {
        let workers = get_mock_workers(3);
        let active_count = workers.iter().filter(|w| w.status != WorkerStatus::Idle).count();
        assert_eq!(active_count, 3);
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
