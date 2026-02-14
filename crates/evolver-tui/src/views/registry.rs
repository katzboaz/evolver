use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Wrap};

use crate::app::App;

/// Mock agent data structure
#[derive(Debug, Clone)]
pub struct Agent {
    pub name: String,
    pub role: String,
    pub generation: u32,
    pub success_rate: f64,
    pub parent_id: Option<usize>,
    pub successes: u32,
    pub failures: u32,
    pub avg_cost: f64,
    pub system_prompt_summary: String,
    pub tools: Vec<String>,
    pub specialization: String,
    pub mutation_history: Vec<String>,
}

impl Agent {
    /// Get performance color based on success rate
    pub fn performance_color(&self) -> Color {
        if self.success_rate >= 0.8 {
            Color::Green
        } else if self.success_rate >= 0.5 {
            Color::Yellow
        } else {
            Color::Red
        }
    }
}

/// Mock agent registry data
fn get_mock_agents() -> Vec<Agent> {
    vec![
        Agent {
            name: "genesis-coordinator".to_string(),
            role: "Orchestrator".to_string(),
            generation: 0,
            success_rate: 0.92,
            parent_id: None,
            successes: 46,
            failures: 4,
            avg_cost: 0.12,
            system_prompt_summary: "Root coordinator agent responsible for task delegation and workflow orchestration".to_string(),
            tools: vec!["git".to_string(), "bash".to_string(), "file_ops".to_string()],
            specialization: "Workflow coordination and task routing".to_string(),
            mutation_history: vec![
                "Gen 0: Initial creation with base orchestration capabilities".to_string(),
            ],
        },
        Agent {
            name: "backend-specialist-1a".to_string(),
            role: "Backend Engineer".to_string(),
            generation: 1,
            success_rate: 0.85,
            parent_id: Some(0),
            successes: 34,
            failures: 6,
            avg_cost: 0.18,
            system_prompt_summary: "Backend development specialist with API design and database integration expertise".to_string(),
            tools: vec!["cargo".to_string(), "npm".to_string(), "docker".to_string(), "database_client".to_string()],
            specialization: "REST API development, PostgreSQL optimization".to_string(),
            mutation_history: vec![
                "Gen 0: Forked from genesis-coordinator".to_string(),
                "Gen 1: Enhanced with database query optimization patterns".to_string(),
            ],
        },
        Agent {
            name: "test-automation-2b".to_string(),
            role: "QA Engineer".to_string(),
            generation: 2,
            success_rate: 0.78,
            parent_id: Some(1),
            successes: 28,
            failures: 8,
            avg_cost: 0.15,
            system_prompt_summary: "Test automation specialist focusing on integration and E2E testing".to_string(),
            tools: vec!["pytest".to_string(), "jest".to_string(), "playwright".to_string()],
            specialization: "Integration testing, test data generation".to_string(),
            mutation_history: vec![
                "Gen 1: Derived from backend-specialist-1a".to_string(),
                "Gen 2: Specialized in test automation with playwright integration".to_string(),
            ],
        },
        Agent {
            name: "api-optimizer-2a".to_string(),
            role: "Performance Engineer".to_string(),
            generation: 2,
            success_rate: 0.67,
            parent_id: Some(1),
            successes: 20,
            failures: 10,
            avg_cost: 0.22,
            system_prompt_summary: "API performance optimization specialist with caching and query tuning focus".to_string(),
            tools: vec!["profiler".to_string(), "redis_cli".to_string(), "k6".to_string()],
            specialization: "API latency optimization, caching strategies".to_string(),
            mutation_history: vec![
                "Gen 1: Branched from backend-specialist-1a".to_string(),
                "Gen 2: Enhanced with Redis caching patterns and query profiling".to_string(),
                "Gen 2: Added load testing capabilities with k6".to_string(),
            ],
        },
    ]
}

/// Calculate indentation depth based on parent relationships
fn calculate_depth(agent_id: usize, agents: &[Agent]) -> usize {
    let mut depth = 0;
    let mut current_id = agent_id;

    while let Some(parent_id) = agents[current_id].parent_id {
        depth += 1;
        current_id = parent_id;
    }

    depth
}

/// Render the agent registry view into the given frame.
///
/// If `app.agents` is non-empty, renders real data from the daemon.
/// Otherwise, falls back to mock data for demonstration.
pub fn render(f: &mut Frame, app: &App) {
    let use_real = !app.agents.is_empty();
    let mock_agents = if use_real { Vec::new() } else { get_mock_agents() };
    let total_agents = if use_real { app.agents.len() } else { mock_agents.len() };

    // Main layout: header, content (split left/right), footer
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),  // Header
            Constraint::Min(0),     // Content
            Constraint::Length(3),  // Footer
        ])
        .split(f.area());

    // Header
    let source = if use_real { "live" } else { "mock" };
    let header_text = format!(
        " Agent Registry ({}) | Total Agents: {} | Search: [Not implemented]",
        source, total_agents
    );
    let header = Paragraph::new(header_text)
        .style(Style::default().fg(Color::Cyan))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Agent Registry "),
        );
    f.render_widget(header, main_chunks[0]);

    // Split content into left (agent tree) and right (detail panel)
    let content_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(55),  // Agent tree
            Constraint::Percentage(45),  // Detail panel
        ])
        .split(main_chunks[1]);

    if use_real {
        // Render real agent data from daemon
        let mut agent_items: Vec<ListItem> = Vec::new();

        for val in app.agents.iter() {
            let name = val.get("name").and_then(|v| v.as_str()).unwrap_or("unknown");
            let role = val.get("role").and_then(|v| v.as_str()).unwrap_or("?");
            let generation = val.get("generation").and_then(|v| v.as_u64()).unwrap_or(0);
            let success_rate = val.get("success_rate").and_then(|v| v.as_f64()).unwrap_or(0.0);

            let line_text = format!(
                "{} | {} | Gen {} | {:.1}%",
                name, role, generation, success_rate * 100.0
            );

            let color = if success_rate >= 0.8 {
                Color::Green
            } else if success_rate >= 0.5 {
                Color::Yellow
            } else {
                Color::Red
            };

            let style = Style::default().fg(color).add_modifier(Modifier::BOLD);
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

        // Detail panel for real data
        let detail_text = if let Some(val) = app.agents.first() {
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
    } else {
        // Render mock agent data (original behavior)
        let mut agent_items: Vec<ListItem> = Vec::new();

        for (idx, agent) in mock_agents.iter().enumerate() {
            let depth = calculate_depth(idx, &mock_agents);
            let indent = "  ".repeat(depth);

            let line_text = format!(
                "{}{} | {} | Gen {} | {:.1}%",
                indent,
                agent.name,
                agent.role,
                agent.generation,
                agent.success_rate * 100.0
            );

            let style = Style::default()
                .fg(agent.performance_color())
                .add_modifier(Modifier::BOLD);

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

        // Right panel: Detail panel (showing first agent as selected)
        let selected_agent = &mock_agents[0];

        let detail_text = vec![
            Line::from(vec![
                Span::styled("Name: ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
                Span::raw(&selected_agent.name),
            ]),
            Line::from(""),
            Line::from(vec![
                Span::styled("Role: ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
                Span::raw(&selected_agent.role),
            ]),
            Line::from(""),
            Line::from(vec![
                Span::styled("System Prompt: ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
            ]),
            Line::from(Span::raw(&selected_agent.system_prompt_summary)),
            Line::from(""),
            Line::from(vec![
                Span::styled("Tools: ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
                Span::raw(selected_agent.tools.join(", ")),
            ]),
            Line::from(""),
            Line::from(vec![
                Span::styled("Specialization: ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
            ]),
            Line::from(Span::raw(&selected_agent.specialization)),
            Line::from(""),
            Line::from(vec![
                Span::styled("Stats: ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
            ]),
            Line::from(format!("  Successes: {}", selected_agent.successes)),
            Line::from(format!("  Failures: {}", selected_agent.failures)),
            Line::from(format!("  Success Rate: {:.1}%", selected_agent.success_rate * 100.0)),
            Line::from(format!("  Avg Cost: ${:.2}", selected_agent.avg_cost)),
            Line::from(""),
            Line::from(vec![
                Span::styled("Mutation History: ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)),
            ]),
        ];

        let mut all_detail_lines = detail_text;
        for mutation in &selected_agent.mutation_history {
            all_detail_lines.push(Line::from(format!("  • {}", mutation)));
        }

        let detail_panel = Paragraph::new(all_detail_lines)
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
    let footer = Paragraph::new(
        " h/l: expand/collapse | j/k: navigate | /: search | d: compare | Enter: invoke | Esc: back",
    )
    .style(Style::default().fg(Color::DarkGray))
    .block(Block::default().borders(Borders::ALL));

    f.render_widget(footer, main_chunks[2]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_does_not_panic() {
        // Create a mock app
        let app = App::new();

        // Create a test backend
        let backend = ratatui::backend::TestBackend::new(120, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();

        // Render should not panic
        terminal.draw(|f| render(f, &app)).unwrap();
    }

    #[test]
    fn test_mock_agents_structure() {
        let agents = get_mock_agents();

        // Should have 4 mock agents
        assert_eq!(agents.len(), 4);

        // First agent should be root (no parent)
        assert!(agents[0].parent_id.is_none());
        assert_eq!(agents[0].generation, 0);

        // Second agent should have genesis as parent
        assert_eq!(agents[1].parent_id, Some(0));
        assert_eq!(agents[1].generation, 1);

        // Third and fourth agents should be generation 2
        assert_eq!(agents[2].generation, 2);
        assert_eq!(agents[3].generation, 2);

        // Both should descend from agent 1
        assert_eq!(agents[2].parent_id, Some(1));
        assert_eq!(agents[3].parent_id, Some(1));
    }

    #[test]
    fn test_agent_performance_color() {
        let high_performer = Agent {
            name: "test".to_string(),
            role: "test".to_string(),
            generation: 0,
            success_rate: 0.9,
            parent_id: None,
            successes: 9,
            failures: 1,
            avg_cost: 0.1,
            system_prompt_summary: "test".to_string(),
            tools: vec![],
            specialization: "test".to_string(),
            mutation_history: vec![],
        };
        assert_eq!(high_performer.performance_color(), Color::Green);

        let mid_performer = Agent {
            success_rate: 0.6,
            ..high_performer.clone()
        };
        assert_eq!(mid_performer.performance_color(), Color::Yellow);

        let low_performer = Agent {
            success_rate: 0.3,
            ..high_performer.clone()
        };
        assert_eq!(low_performer.performance_color(), Color::Red);
    }

    #[test]
    fn test_calculate_depth() {
        let agents = get_mock_agents();

        // Root agent has depth 0
        assert_eq!(calculate_depth(0, &agents), 0);

        // First generation has depth 1
        assert_eq!(calculate_depth(1, &agents), 1);

        // Second generation has depth 2
        assert_eq!(calculate_depth(2, &agents), 2);
        assert_eq!(calculate_depth(3, &agents), 2);
    }

    #[test]
    fn test_agent_genealogy_integrity() {
        let agents = get_mock_agents();

        // Verify all parent_id references are valid
        for (idx, agent) in agents.iter().enumerate() {
            if let Some(parent_id) = agent.parent_id {
                assert!(parent_id < agents.len(), "Invalid parent_id for agent {}", idx);
                assert!(parent_id < idx, "Parent must come before child in list");

                // Parent should be from earlier generation
                assert!(agents[parent_id].generation < agent.generation);
            }
        }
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
}
