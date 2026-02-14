use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Wrap};

use crate::app::App;

/// Render the agent registry view into the given frame.
///
/// Always renders from `app.agents`. Shows empty state when no data.
pub fn render(f: &mut Frame, app: &App) {
    let total_agents = app.agents.len();
    let selected_idx = if total_agents > 0 { app.scroll_offset().min(total_agents - 1) } else { 0 };

    // Main layout
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),  // Header
            Constraint::Min(0),     // Content
            Constraint::Length(3),  // Footer
        ])
        .split(f.area());

    // Header
    let header_text = format!(" Agent Registry | Total Agents: {}", total_agents);
    let header = Paragraph::new(header_text)
        .style(Style::default().fg(Color::Cyan))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Agent Registry "),
        );
    f.render_widget(header, main_chunks[0]);

    if app.agents.is_empty() {
        // Empty state
        let empty = Paragraph::new(" No agents registered \u{2014} agents appear after the first generation")
            .style(Style::default().fg(Color::DarkGray))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Agent Tree (genealogy) "),
            );
        f.render_widget(empty, main_chunks[1]);
    } else {
        // Split content into left (agent list) and right (detail panel)
        let content_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(55),
                Constraint::Percentage(45),
            ])
            .split(main_chunks[1]);

        // Agent list
        let mut agent_items: Vec<ListItem> = Vec::new();
        for (idx, val) in app.agents.iter().enumerate() {
            let name = val.get("name").and_then(|v| v.as_str()).unwrap_or("unknown");
            let role = val.get("role").and_then(|v| v.as_str()).unwrap_or("?");
            let generation = val.get("generation").and_then(|v| v.as_u64()).unwrap_or(0);
            let success_rate = val.get("success_rate").and_then(|v| v.as_f64()).unwrap_or(0.0);

            let line_text = format!(
                "{} | {} | Gen {} | {:.1}%",
                name, role, generation, success_rate * 100.0
            );

            let style = if idx == selected_idx {
                Style::default().fg(Color::White).bg(Color::DarkGray).add_modifier(Modifier::BOLD)
            } else {
                let color = if success_rate >= 0.8 {
                    Color::Green
                } else if success_rate >= 0.5 {
                    Color::Yellow
                } else {
                    Color::Red
                };
                Style::default().fg(color).add_modifier(Modifier::BOLD)
            };
            agent_items.push(ListItem::new(line_text).style(style));
        }

        let agent_list = List::new(agent_items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Agent Tree (genealogy) "),
            )
            .style(Style::default().fg(Color::White));
        f.render_widget(agent_list, content_chunks[0]);

        // Detail panel
        let detail_text = if let Some(val) = app.agents.get(selected_idx) {
            serde_json::to_string_pretty(val).unwrap_or_else(|_| "Error formatting agent".to_string())
        } else {
            "No agents available".to_string()
        };

        let detail_panel = Paragraph::new(detail_text)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Agent Details "),
            )
            .style(Style::default().fg(Color::White))
            .wrap(Wrap { trim: true });
        f.render_widget(detail_panel, content_chunks[1]);
    }

    // Footer
    let footer = Paragraph::new(" j/k: navigate | 1-8: switch view | q: quit ")
        .style(Style::default().fg(Color::DarkGray))
        .block(Block::default().borders(Borders::ALL));
    f.render_widget(footer, main_chunks[2]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_empty_agents() {
        let app = App::new();
        let backend = ratatui::backend::TestBackend::new(120, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|f| render(f, &app)).unwrap();
    }

    #[test]
    fn test_render_with_real_agents_data() {
        let backend = ratatui::backend::TestBackend::new(120, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.agents = vec![
            serde_json::json!({
                "name": "test-agent-1",
                "role": "Backend Engineer",
                "generation": 1,
                "success_rate": 0.85
            }),
            serde_json::json!({
                "name": "test-agent-2",
                "role": "QA Engineer",
                "generation": 2,
                "success_rate": 0.42
            }),
        ];

        terminal.draw(|f| render(f, &app)).unwrap();
    }

    #[test]
    fn test_render_small_terminal() {
        let backend = ratatui::backend::TestBackend::new(40, 15);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let app = App::new();
        terminal.draw(|f| render(f, &app)).unwrap();
    }
}
