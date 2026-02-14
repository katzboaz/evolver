use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

/// Render the Merge Queue view into the given frame.
pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),    // Content
            Constraint::Length(3), // Footer
        ])
        .split(f.area());

    // Filter for MergePending ideas
    let pending: Vec<_> = app
        .ideas
        .iter()
        .filter(|i| i.get("status").and_then(|s| s.as_str()) == Some("MergePending"))
        .collect();

    // Header with merge mode status
    let header_text = Line::from(vec![
        Span::styled(
            " Merge Queue ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("| "),
        Span::styled(
            format!("Mode: {}", app.merge_mode),
            Style::default().fg(if app.merge_mode == "Manual" {
                Color::Yellow
            } else {
                Color::Green
            }),
        ),
        Span::raw(" | "),
        Span::styled(
            format!("{} pending", pending.len()),
            Style::default().fg(Color::White),
        ),
    ]);
    let header = Paragraph::new(header_text).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Merge Queue "),
    );
    f.render_widget(header, chunks[0]);

    // Content
    if pending.is_empty() {
        let content = Paragraph::new(
            " No items in merge queue \u{2014} set merge mode to Manual to review before merging",
        )
        .style(Style::default().fg(Color::DarkGray))
        .block(Block::default().borders(Borders::ALL).title(" Queue "));
        f.render_widget(content, chunks[1]);
    } else {
        let selected_idx = app.scroll_offset().min(pending.len().saturating_sub(1));

        let list_items: Vec<ListItem> = pending
            .iter()
            .enumerate()
            .map(|(idx, val)| {
                let id = val.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                let title = val
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("untitled");
                let id_short = if id.len() > 8 { &id[..8] } else { id };
                let title_display = if title.len() > 50 {
                    format!("{}...", &title[..47])
                } else {
                    title.to_string()
                };

                let line = format!("{} | {}", id_short, title_display);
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

        let queue_list = List::new(list_items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Queue ({}) ", pending.len())),
        );
        f.render_widget(queue_list, chunks[1]);
    }

    // Footer
    let footer = Paragraph::new(" y: approve | n: reject | m: toggle mode | j/k: scroll | 1-8: switch view ")
        .style(Style::default().fg(Color::Gray))
        .block(Block::default().borders(Borders::ALL).title(" Actions "));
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
            phase: "merge".to_string(),
            generation: 10,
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
}
