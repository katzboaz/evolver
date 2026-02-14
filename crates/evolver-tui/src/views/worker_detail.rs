use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

/// Render the worker detail view into the given frame.
///
/// This view displays detailed information about a worker's execution:
/// - Header with worker ID and current idea
/// - Live streaming panel showing worker output
/// - Tool calls panel (right sidebar) showing executed tools
/// - Current file panel (bottom) showing active file being edited
/// - Footer with navigation instructions
pub fn render(f: &mut Frame, app: &App) {
    // Main layout: header, body, footer
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),    // Body
            Constraint::Length(3), // Footer
        ])
        .split(f.area());

    // Render header
    render_header(f, main_chunks[0], app);

    // Body layout: main area (left) and tool calls panel (right)
    let body_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(70), // Main streaming panel
            Constraint::Percentage(30), // Tool calls sidebar
        ])
        .split(main_chunks[1]);

    // Split main area into streaming panel (top) and current file (bottom)
    let main_area_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(70), // Streaming output
            Constraint::Percentage(30), // Current file
        ])
        .split(body_chunks[0]);

    // Render body panels
    render_streaming_panel(f, main_area_chunks[0], app);
    render_current_file_panel(f, main_area_chunks[1], app);
    render_tool_calls_panel(f, body_chunks[1], app);

    // Render footer
    render_footer(f, main_chunks[2]);
}

/// Render the header with worker ID and current idea.
fn render_header(f: &mut Frame, area: ratatui::layout::Rect, _app: &App) {
    let worker_id = "worker-1"; // Placeholder: will be dynamic later
    let idea = "Implement TUI worker detail view"; // Placeholder: will be dynamic later

    let header_text = format!(" Worker: {} | Idea: {}", worker_id, idea);
    let header = Paragraph::new(header_text)
        .style(Style::default().fg(Color::Cyan))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Worker Detail "),
        );
    f.render_widget(header, area);
}

/// Render the live streaming output panel.
fn render_streaming_panel(f: &mut Frame, area: ratatui::layout::Rect, app: &App) {
    // Placeholder streaming content
    let has_status = app.status.is_some();
    let content = if has_status {
        vec![
            Line::from(Span::styled(
                "[2026-02-14 10:23:45] Worker started",
                Style::default().fg(Color::Green),
            )),
            Line::from(Span::styled(
                "[2026-02-14 10:23:46] Reading task requirements...",
                Style::default().fg(Color::White),
            )),
            Line::from(Span::styled(
                "[2026-02-14 10:23:47] Analyzing codebase structure...",
                Style::default().fg(Color::White),
            )),
            Line::from(Span::styled(
                "[2026-02-14 10:23:48] Planning implementation approach...",
                Style::default().fg(Color::Yellow),
            )),
            Line::from(Span::styled(
                "[2026-02-14 10:23:50] Creating file: worker_detail.rs",
                Style::default().fg(Color::Cyan),
            )),
            Line::from(Span::styled(
                "[2026-02-14 10:23:52] Writing tests...",
                Style::default().fg(Color::Cyan),
            )),
            Line::from(Span::styled(
                "[2026-02-14 10:23:54] Running cargo test...",
                Style::default().fg(Color::Magenta),
            )),
            Line::from(Span::styled(
                "[2026-02-14 10:23:56] All tests passing ✓",
                Style::default().fg(Color::Green).add_modifier(Modifier::BOLD),
            )),
        ]
    } else {
        vec![
            Line::from(Span::styled(
                "Waiting for worker connection...",
                Style::default().fg(Color::DarkGray),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "Worker output will stream here in real-time once connected.",
                Style::default().fg(Color::DarkGray),
            )),
        ]
    };

    let streaming_panel = Paragraph::new(content).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Live Output Stream ")
            .title_style(Style::default().fg(Color::Yellow)),
    );

    f.render_widget(streaming_panel, area);
}

/// Render the tool calls panel showing executed tools.
fn render_tool_calls_panel(f: &mut Frame, area: ratatui::layout::Rect, app: &App) {
    let has_status = app.status.is_some();

    let tool_items: Vec<ListItem> = if has_status {
        // Placeholder tool calls with status indicators
        vec![
            ListItem::new(Line::from(vec![
                Span::styled("✓ ", Style::default().fg(Color::Green)),
                Span::styled("Read", Style::default().fg(Color::White)),
                Span::styled(" (app.rs)", Style::default().fg(Color::DarkGray)),
            ])),
            ListItem::new(Line::from(vec![
                Span::styled("✓ ", Style::default().fg(Color::Green)),
                Span::styled("Read", Style::default().fg(Color::White)),
                Span::styled(" (client.rs)", Style::default().fg(Color::DarkGray)),
            ])),
            ListItem::new(Line::from(vec![
                Span::styled("✓ ", Style::default().fg(Color::Green)),
                Span::styled("Write", Style::default().fg(Color::White)),
                Span::styled(" (worker_detail.rs)", Style::default().fg(Color::DarkGray)),
            ])),
            ListItem::new(Line::from(vec![
                Span::styled("⏳ ", Style::default().fg(Color::Yellow)),
                Span::styled("Bash", Style::default().fg(Color::Yellow)),
                Span::styled(" (cargo test)", Style::default().fg(Color::DarkGray)),
            ])),
            ListItem::new(Line::from(vec![
                Span::styled("⏳ ", Style::default().fg(Color::Yellow)),
                Span::styled("Edit", Style::default().fg(Color::Yellow)),
                Span::styled(" (fixing tests)", Style::default().fg(Color::DarkGray)),
            ])),
        ]
    } else {
        vec![ListItem::new(Line::from(Span::styled(
            "No active tools",
            Style::default().fg(Color::DarkGray),
        )))]
    };

    let tool_list = List::new(tool_items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Tool Calls ")
            .title_style(Style::default().fg(Color::Magenta)),
    );

    f.render_widget(tool_list, area);
}

/// Render the current file panel showing the active file being edited.
fn render_current_file_panel(f: &mut Frame, area: ratatui::layout::Rect, app: &App) {
    let has_status = app.status.is_some();

    let content = if has_status {
        vec![
            Line::from(Span::styled(
                "📝 Currently editing:",
                Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "crates/evolver-tui/src/views/worker_detail.rs",
                Style::default().fg(Color::White),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "Lines: 1-200 | Status: Writing tests",
                Style::default().fg(Color::DarkGray),
            )),
        ]
    } else {
        vec![Line::from(Span::styled(
            "No active file",
            Style::default().fg(Color::DarkGray),
        ))]
    };

    let file_panel = Paragraph::new(content).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Current File ")
            .title_style(Style::default().fg(Color::Green)),
    );

    f.render_widget(file_panel, area);
}

/// Render the footer with navigation instructions.
fn render_footer(f: &mut Frame, area: ratatui::layout::Rect) {
    let footer_text = " Esc/Backspace: back to dashboard | 1-8: switch views | q: quit ";
    let footer = Paragraph::new(footer_text)
        .style(Style::default().fg(Color::White))
        .block(Block::default().borders(Borders::ALL));

    f.render_widget(footer, area);
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, View};
    use crate::client::StatusResponse;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn test_render_without_panic_no_status() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.switch_view(View::WorkerDetail);

        let result = terminal.draw(|f| render(f, &app));
        assert!(result.is_ok(), "Render should not panic with no status");
    }

    #[test]
    fn test_render_without_panic_with_status() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.switch_view(View::WorkerDetail);
        app.status = Some(StatusResponse {
            phase: "evolving".to_string(),
            generation: 5,
            active_workers: 2,
            is_running: true,
            ..Default::default()
        });

        let result = terminal.draw(|f| render(f, &app));
        assert!(result.is_ok(), "Render should not panic with status");
    }

    #[test]
    fn test_render_small_terminal() {
        let backend = TestBackend::new(40, 12);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.switch_view(View::WorkerDetail);

        let result = terminal.draw(|f| render(f, &app));
        assert!(result.is_ok(), "Render should not panic on small terminal");
    }

    #[test]
    fn test_render_large_terminal() {
        let backend = TestBackend::new(200, 60);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.switch_view(View::WorkerDetail);
        app.status = Some(StatusResponse {
            phase: "analyzing".to_string(),
            generation: 10,
            active_workers: 4,
            is_running: true,
            ..Default::default()
        });

        let result = terminal.draw(|f| render(f, &app));
        assert!(result.is_ok(), "Render should not panic on large terminal");
    }

    #[test]
    fn test_render_various_terminal_sizes() {
        let sizes = vec![
            (30, 10),   // Minimum
            (80, 24),   // Standard
            (120, 40),  // Medium
            (160, 50),  // Large
            (200, 100), // Extra large
        ];

        for (width, height) in sizes {
            let backend = TestBackend::new(width, height);
            let mut terminal = Terminal::new(backend).unwrap();

            let app = App::new();
            let result = terminal.draw(|f| render(f, &app));

            assert!(
                result.is_ok(),
                "Render should not panic at size {}x{}",
                width,
                height
            );
        }
    }

    #[test]
    fn test_render_with_none_status() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = None;

        let result = terminal.draw(|f| render(f, &app));
        assert!(result.is_ok(), "Render should handle None status gracefully");
    }

    #[test]
    fn test_render_with_some_status() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = Some(StatusResponse {
            phase: "planning".to_string(),
            generation: 1,
            active_workers: 1,
            is_running: true,
            ..Default::default()
        });

        let result = terminal.draw(|f| render(f, &app));
        assert!(result.is_ok(), "Render should handle Some status correctly");
    }

    #[test]
    fn test_render_different_status_values() {
        let test_cases = vec![
            StatusResponse {
                phase: "idle".to_string(),
                generation: 0,
                active_workers: 0,
                is_running: false,
                ..Default::default()
            },
            StatusResponse {
                phase: "evolving".to_string(),
                generation: 42,
                active_workers: 8,
                is_running: true,
                ..Default::default()
            },
            StatusResponse {
                phase: "paused".to_string(),
                generation: 100,
                active_workers: 3,
                is_running: false,
                ..Default::default()
            },
        ];

        for status in test_cases {
            let backend = TestBackend::new(80, 24);
            let mut terminal = Terminal::new(backend).unwrap();

            let mut app = App::new();
            app.status = Some(status);

            let result = terminal.draw(|f| render(f, &app));
            assert!(
                result.is_ok(),
                "Render should handle various status values"
            );
        }
    }

    #[test]
    fn test_header_render_function() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();

        // Test that header renders without panic
        let result = terminal.draw(|f| {
            let area = f.area();
            render_header(f, area, &app);
        });

        assert!(result.is_ok(), "Header should render without panic");
    }

    #[test]
    fn test_streaming_panel_render_function() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();

        let result = terminal.draw(|f| {
            let area = f.area();
            render_streaming_panel(f, area, &app);
        });

        assert!(
            result.is_ok(),
            "Streaming panel should render without panic"
        );
    }

    #[test]
    fn test_tool_calls_panel_render_function() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();

        let result = terminal.draw(|f| {
            let area = f.area();
            render_tool_calls_panel(f, area, &app);
        });

        assert!(
            result.is_ok(),
            "Tool calls panel should render without panic"
        );
    }

    #[test]
    fn test_current_file_panel_render_function() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();

        let result = terminal.draw(|f| {
            let area = f.area();
            render_current_file_panel(f, area, &app);
        });

        assert!(
            result.is_ok(),
            "Current file panel should render without panic"
        );
    }

    #[test]
    fn test_footer_render_function() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let result = terminal.draw(|f| {
            let area = f.area();
            render_footer(f, area);
        });

        assert!(result.is_ok(), "Footer should render without panic");
    }

    #[test]
    fn test_all_panels_render_together() {
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = Some(StatusResponse {
            phase: "testing".to_string(),
            generation: 7,
            active_workers: 3,
            is_running: true,
            ..Default::default()
        });

        let result = terminal.draw(|f| {
            let area = f.area();
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3),
                    Constraint::Min(0),
                    Constraint::Length(3),
                ])
                .split(area);

            render_header(f, chunks[0], &app);
            render_footer(f, chunks[2]);

            let body_chunks = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(70), Constraint::Percentage(30)])
                .split(chunks[1]);

            render_streaming_panel(f, body_chunks[0], &app);
            render_tool_calls_panel(f, body_chunks[1], &app);
        });

        assert!(
            result.is_ok(),
            "All panels should render together without panic"
        );
    }
}
