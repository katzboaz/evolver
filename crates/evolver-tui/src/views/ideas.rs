use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::App;

/// Represents an idea in the evolution system.
#[derive(Debug, Clone, PartialEq)]
pub struct Idea {
    pub id: usize,
    pub title: String,
    pub description: String,
    pub status: IdeaStatus,
    pub idea_type: IdeaType,
    pub complexity: Complexity,
    pub score: f32,
    pub assigned_agent: Option<String>,
    pub outcome: Option<String>,
    pub pool: String,
    pub generation: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdeaStatus {
    Proposed,
    Selected,
    Implemented,
    Failed,
}

impl IdeaStatus {
    fn as_str(&self) -> &str {
        match self {
            IdeaStatus::Proposed => "proposed",
            IdeaStatus::Selected => "selected",
            IdeaStatus::Implemented => "implemented",
            IdeaStatus::Failed => "failed",
        }
    }

    #[allow(dead_code)]
    fn color(&self) -> Color {
        match self {
            IdeaStatus::Proposed => Color::Yellow,
            IdeaStatus::Selected => Color::Cyan,
            IdeaStatus::Implemented => Color::Green,
            IdeaStatus::Failed => Color::Red,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdeaType {
    Feature,
    Refactor,
    Bugfix,
    Performance,
    Documentation,
}

impl IdeaType {
    fn as_str(&self) -> &str {
        match self {
            IdeaType::Feature => "feature",
            IdeaType::Refactor => "refactor",
            IdeaType::Bugfix => "bugfix",
            IdeaType::Performance => "performance",
            IdeaType::Documentation => "docs",
        }
    }

    #[allow(dead_code)]
    fn color(&self) -> Color {
        match self {
            IdeaType::Feature => Color::Blue,
            IdeaType::Refactor => Color::Magenta,
            IdeaType::Bugfix => Color::Red,
            IdeaType::Performance => Color::Yellow,
            IdeaType::Documentation => Color::Cyan,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Complexity {
    Low,
    Medium,
    High,
}

impl Complexity {
    fn as_str(&self) -> &str {
        match self {
            Complexity::Low => "low",
            Complexity::Medium => "medium",
            Complexity::High => "high",
        }
    }
}

/// Helper function to create mock ideas with proper String types.
fn create_mock_ideas() -> Vec<Idea> {
    vec![
        Idea {
            id: 1,
            title: "Add caching layer to daemon status endpoint".to_string(),
            description: "Implement Redis caching for frequently accessed status data to reduce database load and improve response times by ~40%.".to_string(),
            status: IdeaStatus::Implemented,
            idea_type: IdeaType::Performance,
            complexity: Complexity::Medium,
            score: 8.5,
            assigned_agent: Some("worker-01".to_string()),
            outcome: Some("Successfully implemented. Latency reduced from 120ms to 70ms.".to_string()),
            pool: "performance".to_string(),
            generation: 3,
        },
        Idea {
            id: 2,
            title: "Refactor worker selection algorithm".to_string(),
            description: "Replace current round-robin worker selection with priority-based scheduling that considers worker capacity and task complexity.".to_string(),
            status: IdeaStatus::Selected,
            idea_type: IdeaType::Refactor,
            complexity: Complexity::High,
            score: 9.2,
            assigned_agent: Some("worker-02".to_string()),
            outcome: None,
            pool: "core".to_string(),
            generation: 4,
        },
        Idea {
            id: 3,
            title: "Fix race condition in merge queue".to_string(),
            description: "Address race condition when multiple workers attempt to merge simultaneously, causing occasional merge conflicts.".to_string(),
            status: IdeaStatus::Failed,
            idea_type: IdeaType::Bugfix,
            complexity: Complexity::High,
            score: 7.8,
            assigned_agent: Some("worker-03".to_string()),
            outcome: Some("Failed: Requires architectural changes to merge coordination system.".to_string()),
            pool: "bugfix".to_string(),
            generation: 3,
        },
        Idea {
            id: 4,
            title: "Add API documentation generation".to_string(),
            description: "Integrate OpenAPI documentation generator to automatically produce up-to-date API docs from route definitions.".to_string(),
            status: IdeaStatus::Proposed,
            idea_type: IdeaType::Documentation,
            complexity: Complexity::Low,
            score: 6.5,
            assigned_agent: None,
            outcome: None,
            pool: "docs".to_string(),
            generation: 4,
        },
        Idea {
            id: 5,
            title: "Implement health check endpoints".to_string(),
            description: "Add /health and /ready endpoints with detailed component status for Kubernetes liveness and readiness probes.".to_string(),
            status: IdeaStatus::Proposed,
            idea_type: IdeaType::Feature,
            complexity: Complexity::Low,
            score: 7.2,
            assigned_agent: None,
            outcome: None,
            pool: "infrastructure".to_string(),
            generation: 4,
        },
        Idea {
            id: 6,
            title: "Optimize database query performance".to_string(),
            description: "Add composite indexes on frequently queried columns and refactor N+1 query patterns in worker status retrieval.".to_string(),
            status: IdeaStatus::Implemented,
            idea_type: IdeaType::Performance,
            complexity: Complexity::Medium,
            score: 8.9,
            assigned_agent: Some("worker-01".to_string()),
            outcome: Some("Successfully implemented. Query time reduced from 450ms to 85ms.".to_string()),
            pool: "performance".to_string(),
            generation: 3,
        },
    ]
}

/// Render the Ideas Browser view into the given frame.
///
/// If `app.ideas` is non-empty, renders real data from the daemon.
/// Otherwise, falls back to mock data for demonstration.
pub fn render(f: &mut Frame, app: &App) {
    // Use real data if available, otherwise fall back to mock
    let use_real = !app.ideas.is_empty();
    let mock_ideas = if use_real { Vec::new() } else { create_mock_ideas() };
    let idea_count = if use_real { app.ideas.len() } else { mock_ideas.len() };
    let selected_idx = 0; // First idea is selected by default

    // Main layout: vertical split for header, body, footer
    let main_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Length(3), // Filter bar
            Constraint::Min(0),     // Body
            Constraint::Length(3), // Footer
        ])
        .split(f.area());

    // Header
    let source = if use_real { "live" } else { "mock" };
    let header_text = format!(" Ideas Browser ({}) | Total: {} | Filters: status=all type=all pool=all generation=all", source, idea_count);
    let header = Paragraph::new(header_text)
        .style(Style::default().fg(Color::Cyan))
        .block(Block::default().borders(Borders::ALL).title(" Ideas "));
    f.render_widget(header, main_chunks[0]);

    // Filter bar
    let filter_text = " Active filters: [none] | Press / to filter";
    let filter_bar = Paragraph::new(filter_text)
        .style(Style::default().fg(Color::Gray))
        .block(Block::default().borders(Borders::ALL).title(" Filters "));
    f.render_widget(filter_bar, main_chunks[1]);

    // Body: horizontal split for list and detail
    let body_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(60), // Ideas list
            Constraint::Percentage(40), // Detail panel
        ])
        .split(main_chunks[2]);

    if use_real {
        // Render ideas from daemon JSON values
        let list_items: Vec<ListItem> = app
            .ideas
            .iter()
            .enumerate()
            .map(|(idx, val)| {
                let id = val.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                let status = val.get("status").and_then(|v| v.as_str()).unwrap_or("?");
                let title = val.get("title").and_then(|v| v.as_str()).unwrap_or("untitled");
                let score = val.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0);

                // Show short prefix of UUID for display
                let id_short = if id.len() > 8 { &id[..8] } else { id };

                let title_display = if title.len() > 40 {
                    format!("{}...", &title[..37])
                } else {
                    title.to_string()
                };

                let line = format!("{} | {:12} | {:.1} | {}", id_short, status, score, title_display);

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
                .title(" Ideas List ")
                .style(Style::default()),
        );
        f.render_widget(ideas_list, body_chunks[0]);

        // Detail panel for real data
        let detail_text = if let Some(val) = app.ideas.first() {
            let pretty = serde_json::to_string_pretty(val).unwrap_or_default();
            pretty
        } else {
            "No ideas available".to_string()
        };

        let detail_panel = Paragraph::new(detail_text)
            .style(Style::default())
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Detail Panel "),
            );
        f.render_widget(detail_panel, body_chunks[1]);
    } else {
        // Render mock ideas (original behavior)
        let list_items: Vec<ListItem> = mock_ideas
            .iter()
            .enumerate()
            .map(|(idx, idea)| {
                let title_display = if idea.title.len() > 40 {
                    format!("{}...", &idea.title[..37])
                } else {
                    idea.title.clone()
                };

                let line = format!(
                    "{:3} | {:12} | {:11} | {:.1} | {}",
                    idea.id,
                    idea.status.as_str(),
                    idea.idea_type.as_str(),
                    idea.score,
                    title_display
                );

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
                .title(" Ideas List ")
                .style(Style::default()),
        );
        f.render_widget(ideas_list, body_chunks[0]);

        let selected_idea = &mock_ideas[selected_idx];
        let detail_text = format!(
            "ID: {}\n\
            Title: {}\n\
            \n\
            Description:\n\
            {}\n\
            \n\
            Status: {}\n\
            Type: {}\n\
            Complexity: {}\n\
            Score: {:.1}\n\
            Pool: {}\n\
            Generation: {}\n\
            Assigned: {}\n\
            \n\
            Outcome:\n\
            {}",
            selected_idea.id,
            selected_idea.title,
            selected_idea.description,
            selected_idea.status.as_str(),
            selected_idea.idea_type.as_str(),
            selected_idea.complexity.as_str(),
            selected_idea.score,
            selected_idea.pool,
            selected_idea.generation,
            selected_idea
                .assigned_agent
                .as_deref()
                .unwrap_or("unassigned"),
            selected_idea.outcome.as_deref().unwrap_or("n/a")
        );

        let detail_panel = Paragraph::new(detail_text)
            .style(Style::default())
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Detail Panel "),
            );
        f.render_widget(detail_panel, body_chunks[1]);
    }

    // Footer
    let footer_text = " j/k: scroll | /: filter | Enter: detail | Esc: back ";
    let footer = Paragraph::new(footer_text)
        .style(Style::default().fg(Color::Gray))
        .block(Block::default().borders(Borders::ALL).title(" Navigation "));
    f.render_widget(footer, main_chunks[3]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn test_idea_status_as_str() {
        assert_eq!(IdeaStatus::Proposed.as_str(), "proposed");
        assert_eq!(IdeaStatus::Selected.as_str(), "selected");
        assert_eq!(IdeaStatus::Implemented.as_str(), "implemented");
        assert_eq!(IdeaStatus::Failed.as_str(), "failed");
    }

    #[test]
    fn test_idea_type_as_str() {
        assert_eq!(IdeaType::Feature.as_str(), "feature");
        assert_eq!(IdeaType::Refactor.as_str(), "refactor");
        assert_eq!(IdeaType::Bugfix.as_str(), "bugfix");
        assert_eq!(IdeaType::Performance.as_str(), "performance");
        assert_eq!(IdeaType::Documentation.as_str(), "docs");
    }

    #[test]
    fn test_complexity_as_str() {
        assert_eq!(Complexity::Low.as_str(), "low");
        assert_eq!(Complexity::Medium.as_str(), "medium");
        assert_eq!(Complexity::High.as_str(), "high");
    }

    #[test]
    fn test_mock_ideas_structure() {
        let mock_ideas = create_mock_ideas();
        assert_eq!(mock_ideas.len(), 6);

        // Verify first idea
        let first = &mock_ideas[0];
        assert_eq!(first.id, 1);
        assert_eq!(first.status, IdeaStatus::Implemented);
        assert_eq!(first.idea_type, IdeaType::Performance);
        assert_eq!(first.complexity, Complexity::Medium);
        assert_eq!(first.score, 8.5);
        assert!(first.assigned_agent.is_some());
        assert!(first.outcome.is_some());

        // Verify a proposed idea
        let proposed = &mock_ideas[3];
        assert_eq!(proposed.id, 4);
        assert_eq!(proposed.status, IdeaStatus::Proposed);
        assert!(proposed.assigned_agent.is_none());
        assert!(proposed.outcome.is_none());

        // Verify a failed idea
        let failed = &mock_ideas[2];
        assert_eq!(failed.id, 3);
        assert_eq!(failed.status, IdeaStatus::Failed);
        assert!(failed.outcome.is_some());
    }

    #[test]
    fn test_render_doesnt_panic() {
        let backend = TestBackend::new(120, 40);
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
        use crate::client::StatusResponse;

        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let mut app = App::new();
        app.status = Some(StatusResponse {
            phase: "evolution".to_string(),
            generation: 5,
            active_workers: 3,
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
    fn test_idea_status_colors() {
        assert_eq!(IdeaStatus::Proposed.color(), Color::Yellow);
        assert_eq!(IdeaStatus::Selected.color(), Color::Cyan);
        assert_eq!(IdeaStatus::Implemented.color(), Color::Green);
        assert_eq!(IdeaStatus::Failed.color(), Color::Red);
    }

    #[test]
    fn test_idea_type_colors() {
        assert_eq!(IdeaType::Feature.color(), Color::Blue);
        assert_eq!(IdeaType::Refactor.color(), Color::Magenta);
        assert_eq!(IdeaType::Bugfix.color(), Color::Red);
        assert_eq!(IdeaType::Performance.color(), Color::Yellow);
        assert_eq!(IdeaType::Documentation.color(), Color::Cyan);
    }

    #[test]
    fn test_mock_data_has_all_statuses() {
        let mock_ideas = create_mock_ideas();
        let statuses: Vec<IdeaStatus> = mock_ideas.iter().map(|i| i.status).collect();

        assert!(statuses.contains(&IdeaStatus::Proposed));
        assert!(statuses.contains(&IdeaStatus::Selected));
        assert!(statuses.contains(&IdeaStatus::Implemented));
        assert!(statuses.contains(&IdeaStatus::Failed));
    }

    #[test]
    fn test_mock_data_has_diverse_types() {
        let mock_ideas = create_mock_ideas();
        let types: Vec<IdeaType> = mock_ideas.iter().map(|i| i.idea_type).collect();

        assert!(types.contains(&IdeaType::Feature));
        assert!(types.contains(&IdeaType::Refactor));
        assert!(types.contains(&IdeaType::Bugfix));
        assert!(types.contains(&IdeaType::Performance));
        assert!(types.contains(&IdeaType::Documentation));
    }

    #[test]
    fn test_mock_data_score_ranges() {
        let mock_ideas = create_mock_ideas();
        for idea in &mock_ideas {
            assert!(idea.score >= 0.0);
            assert!(idea.score <= 10.0);
        }
    }

    #[test]
    fn test_idea_clone_and_equality() {
        let mock_ideas = create_mock_ideas();
        let idea1 = mock_ideas[0].clone();
        let idea2 = mock_ideas[0].clone();
        assert_eq!(idea1, idea2);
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

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }

    #[test]
    fn test_render_with_empty_ideas_falls_back_to_mock() {
        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();

        let app = App::new();
        assert!(app.ideas.is_empty());

        terminal
            .draw(|f| {
                render(f, &app);
            })
            .unwrap();
    }
}
