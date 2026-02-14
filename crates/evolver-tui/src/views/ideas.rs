use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

/// Render the Ideas Browser view into the given frame.
///
/// Always renders from `app.ideas`. Shows empty state when no data.
pub fn render(f: &mut Frame, app: &App) {
    let idea_count = app.ideas.len();
    let selected_idx = if idea_count > 0 { app.scroll_offset().min(idea_count - 1) } else { 0 };

    let has_input = app.input_mode.is_some();

    // Main layout — reserve extra space for input bar when active
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(if has_input {
            vec![
                Constraint::Length(3), // Header
                Constraint::Min(0),    // Body
                Constraint::Length(3), // Footer
                Constraint::Length(3), // Input bar
            ]
        } else {
            vec![
                Constraint::Length(3), // Header
                Constraint::Min(0),    // Body
                Constraint::Length(3), // Footer
            ]
        })
        .split(f.area());

    // Header
    let header_text = format!(" Ideas Browser | Total: {}", idea_count);
    let header = Paragraph::new(header_text)
        .style(Style::default().fg(Color::Cyan))
        .block(Block::default().borders(Borders::ALL).title(" Ideas "));
    f.render_widget(header, main_chunks[0]);

    if app.ideas.is_empty() {
        // Empty state
        let empty = Paragraph::new(" No ideas yet \u{2014} ideas will appear after the Ideation phase")
            .style(Style::default().fg(Color::DarkGray))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Ideas List "),
            );
        f.render_widget(empty, main_chunks[1]);
    } else {
        // Body: horizontal split for list and detail
        let body_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(60),
                Constraint::Percentage(40),
            ])
            .split(main_chunks[1]);

        // Ideas list
        let list_items: Vec<ListItem> = app
            .ideas
            .iter()
            .enumerate()
            .map(|(idx, val)| {
                let id = val.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                let status = val.get("status").and_then(|v| v.as_str()).unwrap_or("?");
                let title = val.get("title").and_then(|v| v.as_str()).unwrap_or("untitled");
                let score = val.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let priority = val.get("user_priority").and_then(|v| v.as_i64()).unwrap_or(0);

                let priority_indicator = match priority {
                    p if p >= 2 => "++",
                    1 => "+ ",
                    -1 => "- ",
                    p if p <= -2 => "--",
                    _ => "  ",
                };

                let id_short = if id.len() > 8 { &id[..8] } else { id };
                let title_display = if title.len() > 40 {
                    format!("{}...", &title[..37])
                } else {
                    title.to_string()
                };

                let line = format!("{} {} | {:12} | {:.1} | {}", priority_indicator, id_short, status, score, title_display);

                let style = if idx == selected_idx {
                    Style::default()
                        .fg(Color::White)
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };

                ListItem::new(line).style(style)
            })
            .collect();

        let ideas_list = List::new(list_items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Ideas List "),
        );
        f.render_widget(ideas_list, body_chunks[0]);

        // Detail panel
        let detail_text = if let Some(val) = app.ideas.get(selected_idx) {
            serde_json::to_string_pretty(val).unwrap_or_default()
        } else {
            "No ideas available".to_string()
        };

        let detail_panel = Paragraph::new(detail_text)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Detail Panel "),
            );
        f.render_widget(detail_panel, body_chunks[1]);
    }

    // Footer
    let footer_text = " +/-: priority | d: delete | a: add idea | R: retry | j/k: navigate ";
    let footer = Paragraph::new(footer_text)
        .style(Style::default().fg(Color::Gray))
        .block(Block::default().borders(Borders::ALL).title(" Actions "));
    f.render_widget(footer, main_chunks[2]);

    // Input bar (when input mode is active)
    if let Some(ref input) = app.input_mode {
        let input_text = Line::from(vec![
            Span::styled(
                &input.prompt,
                Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            ),
            Span::raw(&input.buffer),
            Span::styled(
                "_",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::SLOW_BLINK),
            ),
        ]);
        let input_bar = Paragraph::new(input_text).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Input ")
                .style(Style::default().fg(Color::Cyan)),
        );
        f.render_widget(input_bar, main_chunks[3]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn test_render_empty_ideas() {
        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();
        assert!(app.ideas.is_empty());

        terminal.draw(|f| render(f, &app)).unwrap();
    }

    #[test]
    fn test_render_with_real_ideas_data() {
        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.ideas = vec![
            serde_json::json!({
                "id": "550e8400-e29b-41d4-a716-446655440000",
                "title": "Test idea from daemon",
                "status": "proposed",
                "score": 7.5
            }),
            serde_json::json!({
                "id": "6ba7b810-9dad-11d1-80b4-00c04fd430c8",
                "title": "Another idea",
                "status": "implemented",
                "score": 9.0
            }),
        ];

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
