use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use crate::app::App;

/// Render the generation history view into the given frame.
///
/// Always renders from `app.history_text`. Shows empty state when no data.
pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),    // Content
            Constraint::Length(3), // Footer
        ])
        .split(f.area());

    // Header
    let header = Paragraph::new(" Generation History")
        .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" History "),
        );
    f.render_widget(header, chunks[0]);

    // Content
    if app.history_text.is_empty() {
        let empty = Paragraph::new(" No history \u{2014} history data will appear after the first completed generation")
            .style(Style::default().fg(Color::DarkGray))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" History Report "),
            );
        f.render_widget(empty, chunks[1]);
    } else {
        let scroll_offset = app.scroll_offset();
        let content = Paragraph::new(app.history_text.as_str())
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" History Report "),
            )
            .wrap(Wrap { trim: false })
            .scroll((scroll_offset.min(u16::MAX as usize) as u16, 0));
        f.render_widget(content, chunks[1]);
    }

    // Footer
    let footer = Paragraph::new(" j/k: scroll | 1-8: switch view | q: quit ")
        .style(Style::default().fg(Color::DarkGray))
        .block(Block::default().borders(Borders::ALL));
    f.render_widget(footer, chunks[2]);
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
    fn test_render_empty_history() {
        let backend = TestBackend::new(80, 30);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();
        assert!(app.history_text.is_empty());

        terminal.draw(|f| render(f, &app)).unwrap();
    }

    #[test]
    fn test_render_with_real_history_text() {
        let backend = TestBackend::new(100, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.history_text = "# Generation History\n\nGen 1: 12 successes, 8 failures\nGen 2: 15 successes, 5 failures\n".to_string();

        terminal.draw(|f| render(f, &app)).unwrap();
    }

    #[test]
    fn test_render_small_terminal() {
        let backend = TestBackend::new(40, 15);
        let mut terminal = Terminal::new(backend).unwrap();
        let app = App::new();
        terminal.draw(|f| render(f, &app)).unwrap();
    }
}
