use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

/// Render the worker detail view into the given frame.
pub fn render(f: &mut Frame, app: &App) {
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(0),    // Body
            Constraint::Length(3), // Footer
        ])
        .split(f.area());

    // Header
    let worker_count = app
        .status
        .as_ref()
        .map(|s| s.worker_count())
        .unwrap_or(0);

    let header_text = format!(" Worker Detail | {} active worker{}", worker_count, if worker_count == 1 { "" } else { "s" });
    let header = Paragraph::new(header_text)
        .style(Style::default().fg(Color::Cyan))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Worker Detail "),
        );
    f.render_widget(header, main_chunks[0]);

    // Body: worker cards or empty state
    let workers = app.status.as_ref().map(|s| &s.active_workers[..]).unwrap_or(&[]);

    if workers.is_empty() {
        let empty = Paragraph::new("No active workers")
            .style(Style::default().fg(Color::DarkGray))
            .alignment(Alignment::Center)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Workers "),
            );
        f.render_widget(empty, main_chunks[1]);
    } else {
        // Build a list of worker cards
        let scroll = app.scroll_offset();
        let visible_area_height = main_chunks[1].height.saturating_sub(2) as usize; // minus borders
        let lines_per_worker = 4; // id + title + pool/progress + blank
        let total_lines = workers.len() * lines_per_worker;
        let max_scroll = total_lines.saturating_sub(visible_area_height);
        let effective_scroll = scroll.min(max_scroll);

        let mut items: Vec<ListItem> = Vec::new();
        for w in workers {
            let id_short = if w.idea_id.len() > 8 { &w.idea_id[..8] } else { &w.idea_id };

            // Compute elapsed
            let elapsed = if let Ok(start) = chrono::DateTime::parse_from_rfc3339(&w.started_at) {
                let dur = chrono::Utc::now().signed_duration_since(start);
                let s = dur.num_seconds().max(0);
                format!("{}m{}s", s / 60, s % 60)
            } else {
                "?".to_string()
            };

            items.push(ListItem::new(Line::from(vec![
                Span::styled(format!("  {} ", id_short), Style::default().fg(Color::Yellow)),
                Span::styled(&w.title, Style::default().fg(Color::White).add_modifier(Modifier::BOLD)),
            ])));
            items.push(ListItem::new(Line::from(vec![
                Span::styled(format!("  pool: {} ", w.pool), Style::default().fg(Color::Cyan)),
                Span::styled(format!("| elapsed: {} ", elapsed), Style::default().fg(Color::Gray)),
                Span::styled(format!("| progress: {:.0}%", w.progress * 100.0), Style::default().fg(Color::Green)),
            ])));
            items.push(ListItem::new(""));
        }

        // Skip items based on scroll (approximate line-based scroll)
        let display_items: Vec<ListItem> = items.into_iter().skip(effective_scroll).collect();

        let worker_list = List::new(display_items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Workers "),
        );
        f.render_widget(worker_list, main_chunks[1]);
    }

    // Footer
    let footer_text = " j/k: scroll | 1-8: switch views | q: quit ";
    let footer = Paragraph::new(footer_text)
        .style(Style::default().fg(Color::White))
        .block(Block::default().borders(Borders::ALL));
    f.render_widget(footer, main_chunks[2]);
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::View;
    use crate::client::{ActiveWorkerInfo, StatusResponse};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn test_render_without_panic_no_status() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.switch_view(View::WorkerDetail);

        terminal.draw(|f| render(f, &app)).unwrap();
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
            active_workers: vec![
                ActiveWorkerInfo {
                    idea_id: "550e8400-e29b-41d4-a716-446655440000".to_string(),
                    title: "Add caching layer".to_string(),
                    progress: 0.45,
                    pool: "performance".to_string(),
                    started_at: chrono::Utc::now().to_rfc3339(),
                },
            ],
            is_running: true,
            ..Default::default()
        });

        terminal.draw(|f| render(f, &app)).unwrap();
    }

    #[test]
    fn test_render_empty_workers() {
        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = Some(StatusResponse {
            phase: "idle".to_string(),
            generation: 0,
            active_workers: vec![],
            is_running: false,
            ..Default::default()
        });

        terminal.draw(|f| render(f, &app)).unwrap();
    }

    #[test]
    fn test_render_small_terminal() {
        let backend = TestBackend::new(40, 12);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();
        terminal.draw(|f| render(f, &app)).unwrap();
    }
}
