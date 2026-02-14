use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

/// Render a centered help overlay popup showing all keybindings.
pub fn render_help_overlay(f: &mut Frame) {
    let area = centered_rect(60, 70, f.area());

    // Clear the area behind the popup
    f.render_widget(Clear, area);

    let bindings: Vec<(&str, &str)> = vec![
        ("1-8", "Switch to view 1-8"),
        ("Tab", "Next view"),
        ("Shift+Tab", "Previous view"),
        ("j / Down", "Scroll down"),
        ("k / Up", "Scroll up"),
        ("g / Home", "Jump to top"),
        ("G / End", "Jump to bottom"),
        ("PgDn", "Scroll down 10 lines"),
        ("PgUp", "Scroll up 10 lines"),
        ("r", "Send Run command"),
        ("p", "Send Pause command"),
        ("s", "Send Stop command"),
        (":", "Enter command mode"),
        ("?", "Toggle this help"),
        ("q / Esc", "Quit"),
    ];

    let lines: Vec<Line> = bindings
        .iter()
        .map(|(key, desc)| {
            Line::from(vec![
                Span::styled(
                    format!("  {:14}", key),
                    Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                ),
                Span::styled(*desc, Style::default().fg(Color::White)),
            ])
        })
        .collect();

    let help = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Help — Keybindings ")
            .title_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
            .style(Style::default().bg(Color::Black)),
    );

    f.render_widget(help, area);
}

/// Create a centered rectangle with the given percentage of width and height.
fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn test_render_help_overlay_doesnt_panic() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_help_overlay(f)).unwrap();
    }

    #[test]
    fn test_render_help_overlay_small_terminal() {
        let backend = TestBackend::new(30, 10);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render_help_overlay(f)).unwrap();
    }

    #[test]
    fn test_centered_rect() {
        let outer = Rect::new(0, 0, 100, 50);
        let inner = centered_rect(60, 70, outer);
        // Inner should be smaller than outer
        assert!(inner.width <= outer.width);
        assert!(inner.height <= outer.height);
        // Inner should be centered
        assert!(inner.x > 0);
        assert!(inner.y > 0);
    }
}
