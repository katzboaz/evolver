use crate::budget::BudgetConfig;
use crate::loop_engine::{AgentLoopEngine, ApiClient, LoopError};
use evolver_core::types::{
    AgentDefinition, AgentId, Complexity, FailureInsights, Idea, IdeaId, IdeaStatus, IdeaType,
    ImprovementAxis, KnowledgeBrief, Pool,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, Error)]
pub enum IdeationError {
    #[error("Agent loop error: {0}")]
    LoopError(#[from] LoopError),
    #[error("Failed to parse ideation output: {0}")]
    ParseError(String),
}

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

/// Configuration for the ideation orchestrator.
#[derive(Debug, Clone)]
pub struct IdeationConfig {
    /// Maximum number of agents to run concurrently.
    pub max_agents: usize,
    /// Maximum ideas each agent may produce.
    pub max_ideas_per_agent: usize,
    /// Jaccard word-overlap threshold for title deduplication (0.0 .. 1.0).
    pub dedup_threshold: f32,
    /// Model to use for ideation agents.
    pub model: String,
}

impl Default for IdeationConfig {
    fn default() -> Self {
        Self {
            max_agents: 5,
            max_ideas_per_agent: 3,
            dedup_threshold: 0.7,
            model: "claude-sonnet-4-5-20250929".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Context & Output
// ---------------------------------------------------------------------------

/// Context passed to each ideation agent.
#[derive(Debug, Clone, Serialize)]
pub struct IdeationContext {
    pub project_summary: String,
    pub axes: Vec<ImprovementAxis>,
    pub research_brief: Option<KnowledgeBrief>,
    pub failure_insights: Option<FailureInsights>,
    pub previous_idea_titles: Vec<String>,
}

/// Result from the ideation orchestrator.
#[derive(Debug, Clone)]
pub struct IdeationOutput {
    pub ideas: Vec<Idea>,
    pub agents_used: Vec<AgentId>,
}

// ---------------------------------------------------------------------------
// Intermediate serde structs for agent JSON output
// ---------------------------------------------------------------------------

/// Wrapper that the agents produce: `{ "ideas": [...] }`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct IdeaResponseWrapper {
    ideas: Vec<IdeaJson>,
}

/// A single idea as emitted by an agent (before we assign IDs / timestamps).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct IdeaJson {
    title: String,
    description: String,
    #[serde(rename = "type")]
    idea_type: String,
    complexity: String,
    rationale: String,
    #[serde(default)]
    files_likely_affected: Vec<String>,
}

// ---------------------------------------------------------------------------
// Prompt templates
// ---------------------------------------------------------------------------

const IDEATION_SYSTEM_PROMPT_TEMPLATE: &str = "\
You are an ideation agent named \"{agent_name}\". Your personality and focus area is defined by \
your system prompt below.

{agent_system_prompt}

Given the project context, improvement axes, research findings, failure insights, and previous \
ideas below, propose up to {max_ideas} concrete improvement ideas.

Output a JSON object with this exact structure (no markdown fences or extra text):
{{
  \"ideas\": [
    {{
      \"title\": \"short descriptive title\",
      \"description\": \"detailed description of what to change and how\",
      \"type\": \"feature\" | \"bugfix\" | \"refactor\" | \"performance\" | \"security\" | \"documentation\" | \"test\",
      \"complexity\": \"trivial\" | \"small\" | \"medium\" | \"large\" | \"massive\",
      \"rationale\": \"why this improvement matters\",
      \"files_likely_affected\": [\"path/to/file.rs\"]
    }}
  ]
}}";

// ---------------------------------------------------------------------------
// Similarity & deduplication
// ---------------------------------------------------------------------------

/// Compute Jaccard word-overlap similarity between two titles.
///
/// Both titles are lowercased and split on whitespace. The similarity is
/// `|intersection| / |union|`.
pub fn title_similarity(a: &str, b: &str) -> f32 {
    let words_a: HashSet<String> = a
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect();
    let words_b: HashSet<String> = b
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect();

    if words_a.is_empty() && words_b.is_empty() {
        return 1.0;
    }
    if words_a.is_empty() || words_b.is_empty() {
        return 0.0;
    }

    let intersection = words_a.intersection(&words_b).count();
    let union = words_a.union(&words_b).count();

    intersection as f32 / union as f32
}

/// Remove duplicate ideas whose titles exceed `threshold` Jaccard similarity.
/// Keeps the first occurrence.
pub fn dedup_ideas(ideas: &mut Vec<Idea>, threshold: f32) {
    let mut kept_titles: Vec<String> = Vec::new();
    ideas.retain(|idea| {
        let dominated = kept_titles
            .iter()
            .any(|existing| title_similarity(existing, &idea.title) >= threshold);
        if dominated {
            false
        } else {
            kept_titles.push(idea.title.clone());
            true
        }
    });
}

// ---------------------------------------------------------------------------
// Prompt building helpers
// ---------------------------------------------------------------------------

fn build_system_prompt(agent: &AgentDefinition, max_ideas: usize) -> String {
    IDEATION_SYSTEM_PROMPT_TEMPLATE
        .replace("{agent_name}", &agent.name)
        .replace("{agent_system_prompt}", &agent.system_prompt)
        .replace("{max_ideas}", &max_ideas.to_string())
}

fn build_user_message(context: &IdeationContext) -> String {
    let mut parts = vec![
        format!("## Project Summary\n{}", context.project_summary),
        format!(
            "## Improvement Axes\n{}",
            context
                .axes
                .iter()
                .map(|a| format!(
                    "- **{}**: {} (relevance: {:.1})",
                    a.name, a.description, a.relevance
                ))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    ];

    if let Some(ref brief) = context.research_brief {
        parts.push(format!(
            "## Research Findings\n{}",
            brief
                .findings
                .iter()
                .map(|f| format!("- **{}** ({}): {}", f.topic, f.axis, f.summary))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }

    if let Some(ref insights) = context.failure_insights {
        let patterns = insights
            .anti_patterns
            .iter()
            .map(|p| format!("- {} ({}x)", p.description, p.occurrences))
            .collect::<Vec<_>>()
            .join("\n");
        if !patterns.is_empty() {
            parts.push(format!("## Known Anti-Patterns\n{patterns}"));
        }
    }

    if !context.previous_idea_titles.is_empty() {
        parts.push(format!(
            "## Previous Ideas (avoid duplicates)\n{}",
            context
                .previous_idea_titles
                .iter()
                .map(|t| format!("- {t}"))
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }

    parts.join("\n\n")
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

fn parse_idea_type(s: &str) -> IdeaType {
    match s.to_lowercase().as_str() {
        "feature" => IdeaType::Feature,
        "bugfix" | "bug" => IdeaType::Bug,
        "refactor" | "performance" | "security" | "documentation" | "test" => IdeaType::Refactor,
        _ => IdeaType::Feature,
    }
}

fn parse_complexity(s: &str) -> Complexity {
    match s.to_lowercase().as_str() {
        "trivial" | "small" => Complexity::Small,
        "medium" => Complexity::Medium,
        "large" | "massive" => Complexity::Large,
        _ => Complexity::Medium,
    }
}

/// Extract the first ```json ... ``` block from text, or return the whole text
/// if no fences are found.
fn extract_json_str(text: &str) -> &str {
    let trimmed = text.trim();
    if let Some(start) = trimmed.find("```json") {
        let after_marker = &trimmed[start + "```json".len()..];
        if let Some(end) = after_marker.find("```") {
            return after_marker[..end].trim();
        }
    }
    if let Some(start) = trimmed.find("```") {
        let after_marker = &trimmed[start + "```".len()..];
        if let Some(end) = after_marker.find("```") {
            return after_marker[..end].trim();
        }
    }
    trimmed
}

/// Parse the agent response JSON into a `Vec<Idea>`.
///
/// Accepts either `{ "ideas": [...] }` or a bare `[...]` array.
pub fn parse_ideas_from_json(
    text: &str,
    source_agent_id: AgentId,
    generation: u32,
    max_ideas: usize,
) -> Result<Vec<Idea>, IdeationError> {
    let json_str = extract_json_str(text);

    let raw_ideas: Vec<IdeaJson> =
        if let Ok(wrapper) = serde_json::from_str::<IdeaResponseWrapper>(json_str) {
            wrapper.ideas
        } else if let Ok(array) = serde_json::from_str::<Vec<IdeaJson>>(json_str) {
            array
        } else {
            return Err(IdeationError::ParseError(format!(
                "Could not parse as {{ideas: [...]}} or [...]: {}",
                &json_str[..json_str.len().min(200)]
            )));
        };

    let ideas = raw_ideas
        .into_iter()
        .take(max_ideas)
        .map(|raw| Idea {
            id: IdeaId::new(),
            title: raw.title,
            description: raw.description,
            idea_type: parse_idea_type(&raw.idea_type),
            complexity: parse_complexity(&raw.complexity),
            rationale: raw.rationale,
            files_likely_affected: raw
                .files_likely_affected
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            status: IdeaStatus::Queued,
            pool: Pool::Exploit, // Default; allocator will reassign
            source_agent_id,
            generation,
            scores: None,
            created_at: chrono::Utc::now(),
            user_priority: 0,
            source: "agent".to_string(),
        })
        .collect();

    Ok(ideas)
}

// ---------------------------------------------------------------------------
// Arc wrapper for spawning into tokio tasks
// ---------------------------------------------------------------------------

/// Thin `Clone`-able wrapper around `Arc<C>` that implements `ApiClient`.
/// Needed so we can move owned `ApiClient` values into `tokio::spawn` tasks
/// while sharing the underlying client.
struct ArcClient<C>(Arc<C>);

impl<C> Clone for ArcClient<C> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

#[async_trait::async_trait]
impl<C: ApiClient> ApiClient for ArcClient<C> {
    async fn send_messages(
        &self,
        request: &crate::api::MessagesRequest,
    ) -> crate::api::Result<crate::api::MessagesResponse> {
        self.0.send_messages(request).await
    }
}

// ---------------------------------------------------------------------------
// Orchestrator
// ---------------------------------------------------------------------------

/// Run the ideation orchestrator.
///
/// Dispatches each `AgentDefinition` to its own `AgentLoopEngine`, running
/// them concurrently via `tokio::spawn` + `futures::future::join_all`.
/// Results are collected, parsed, and deduplicated before returning.
pub async fn run_ideation<C: ApiClient + 'static>(
    client: C,
    budget_per_agent: BudgetConfig,
    agents: Vec<AgentDefinition>,
    context: IdeationContext,
    config: IdeationConfig,
) -> Result<IdeationOutput, IdeationError> {
    let agents_to_use: Vec<AgentDefinition> = agents.into_iter().take(config.max_agents).collect();

    if agents_to_use.is_empty() {
        return Ok(IdeationOutput {
            ideas: vec![],
            agents_used: vec![],
        });
    }

    let agents_used: Vec<AgentId> = agents_to_use.iter().map(|a| a.id).collect();
    let shared_client = ArcClient(Arc::new(client));
    let shared_context = Arc::new(context);

    let mut handles = Vec::new();
    for agent in agents_to_use {
        let client = shared_client.clone();
        let ctx = Arc::clone(&shared_context);
        let budget = budget_per_agent.clone();
        let max_ideas = config.max_ideas_per_agent;

        let model = config.model.clone();
        let handle = tokio::spawn(async move {
            let system_prompt = build_system_prompt(&agent, max_ideas);
            let user_message = build_user_message(&ctx);
            let engine = AgentLoopEngine::new(client, vec![], budget)
                .with_model(&model);
            let result = engine.run(&user_message, Some(&system_prompt)).await?;
            parse_ideas_from_json(&result.final_text, agent.id, agent.generation, max_ideas)
        });
        handles.push(handle);
    }

    let results = futures::future::join_all(handles).await;

    let mut all_ideas: Vec<Idea> = Vec::new();
    for (i, result) in results.into_iter().enumerate() {
        match result {
            Ok(Ok(ideas)) => {
                tracing::info!(agent_index = i, ideas_count = ideas.len(), "Ideation agent produced ideas");
                all_ideas.extend(ideas);
            }
            Ok(Err(e)) => {
                tracing::warn!(agent_index = i, error = %e, "Ideation agent failed, skipping");
            }
            Err(e) => {
                tracing::warn!(agent_index = i, error = %e, "Ideation agent task panicked, skipping");
            }
        }
    }

    dedup_ideas(&mut all_ideas, config.dedup_threshold);

    Ok(IdeationOutput {
        ideas: all_ideas,
        agents_used,
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loop_engine::testing::*;
    use evolver_core::types::{AgentRole, AgentStatus};

    // -- helpers --

    fn test_agent(name: &str) -> AgentDefinition {
        AgentDefinition {
            id: AgentId::new(),
            name: name.to_string(),
            generation: 0,
            parent_id: None,
            role: AgentRole::Ideation,
            system_prompt: format!("You are {name}, focused on improvements."),
            tool_set: vec!["file_read".to_string()],
            model: "claude-sonnet-4-5-20250929".to_string(),
            temperature: 0.7,
            max_turns: 50,
            timeout_seconds: 1800,
            origin_project: None,
            origin_domain: vec![],
            origin_tech_stack: vec![],
            total_invocations: 10,
            success_rate: 0.8,
            avg_quality_score: 0.0,
            avg_cost_per_invocation: 0.0,
            ideas_merged_count: 0,
            status: AgentStatus::Active,
            created_at: chrono::Utc::now(),
            last_invoked_at: None,
        }
    }

    fn test_context() -> IdeationContext {
        IdeationContext {
            project_summary: "A CLI tool for data processing".to_string(),
            axes: vec![ImprovementAxis {
                name: "Performance".to_string(),
                description: "Reduce processing latency".to_string(),
                relevance: 0.9,
                current_state: "Average".to_string(),
                directions: vec!["Caching".to_string()],
            }],
            research_brief: None,
            failure_insights: None,
            previous_idea_titles: vec![],
        }
    }

    fn make_test_idea(title: &str, source_agent_id: AgentId) -> Idea {
        Idea {
            id: IdeaId::new(),
            title: title.to_string(),
            description: "test".to_string(),
            idea_type: IdeaType::Feature,
            complexity: Complexity::Small,
            rationale: "test".to_string(),
            files_likely_affected: vec![],
            status: IdeaStatus::Queued,
            pool: Pool::Exploit,
            source_agent_id,
            generation: 1,
            scores: None,
            created_at: chrono::Utc::now(),
            user_priority: 0,
            source: "agent".to_string(),
        }
    }

    // -- test_ideation_config_default --

    #[test]
    fn test_ideation_config_default() {
        let config = IdeationConfig::default();
        assert_eq!(config.max_agents, 5);
        assert_eq!(config.max_ideas_per_agent, 3);
        assert!((config.dedup_threshold - 0.7).abs() < f32::EPSILON);
    }

    // -- title_similarity tests --

    #[test]
    fn test_title_similarity_identical() {
        let sim = title_similarity("Add caching", "Add caching");
        assert!(
            (sim - 1.0).abs() < f32::EPSILON,
            "Identical titles should have similarity 1.0, got {sim}"
        );
    }

    #[test]
    fn test_title_similarity_partial() {
        // "Add Redis caching" => {add, redis, caching}
        // "Add caching layer"  => {add, caching, layer}
        // intersection = {add, caching} = 2
        // union = {add, redis, caching, layer} = 4
        // similarity = 2/4 = 0.5
        let sim = title_similarity("Add Redis caching", "Add caching layer");
        assert!(
            sim > 0.3,
            "Partial overlap should be > 0.3, got {sim}"
        );
    }

    #[test]
    fn test_title_similarity_different() {
        // "Fix login bug"              => {fix, login, bug}
        // "Add performance monitoring" => {add, performance, monitoring}
        // intersection = {} = 0
        // union = {fix, login, bug, add, performance, monitoring} = 6
        // similarity = 0/6 = 0.0
        let sim = title_similarity("Fix login bug", "Add performance monitoring");
        assert!(
            sim < 0.3,
            "Unrelated titles should be < 0.3, got {sim}"
        );
    }

    // -- dedup tests --

    #[test]
    fn test_dedup_removes_similar_ideas() {
        let agent_id = AgentId::new();
        let mut ideas = vec![
            make_test_idea("Add caching layer", agent_id),
            make_test_idea("Add caching layer for queries", agent_id),
            make_test_idea("Fix memory leak in connection pool", agent_id),
        ];
        // "Add caching layer" vs "Add caching layer for queries"
        // words_a = {add, caching, layer}  words_b = {add, caching, layer, for, queries}
        // intersection = 3, union = 5, sim = 0.6
        // With threshold 0.5 the second should be removed.
        dedup_ideas(&mut ideas, 0.5);
        assert_eq!(ideas.len(), 2);
        assert_eq!(ideas[0].title, "Add caching layer");
        assert_eq!(ideas[1].title, "Fix memory leak in connection pool");
    }

    #[test]
    fn test_dedup_keeps_different_ideas() {
        let agent_id = AgentId::new();
        let mut ideas = vec![
            make_test_idea("Add caching", agent_id),
            make_test_idea("Fix memory leak", agent_id),
        ];
        dedup_ideas(&mut ideas, 0.7);
        assert_eq!(ideas.len(), 2);
    }

    #[test]
    fn test_dedup_exact_duplicates() {
        let agent_id = AgentId::new();
        let mut ideas = vec![
            make_test_idea("Add caching", agent_id),
            make_test_idea("Add caching", agent_id),
        ];
        dedup_ideas(&mut ideas, 0.7);
        assert_eq!(ideas.len(), 1);
    }

    // -- parse tests --

    #[test]
    fn test_parse_ideas_from_json_block() {
        let agent_id = AgentId::new();
        let json = serde_json::json!({
            "ideas": [
                {
                    "title": "Add caching layer",
                    "description": "Cache database queries using Redis",
                    "type": "feature",
                    "complexity": "medium",
                    "rationale": "Reduce latency by 50%",
                    "files_likely_affected": ["src/db.rs", "src/cache.rs"]
                },
                {
                    "title": "Fix null pointer in auth",
                    "description": "Handle missing token gracefully",
                    "type": "bugfix",
                    "complexity": "small",
                    "rationale": "Prevents crash on unauthenticated requests",
                    "files_likely_affected": ["src/auth.rs"]
                }
            ]
        });
        let text = format!("```json\n{}\n```", json);
        let ideas = parse_ideas_from_json(&text, agent_id, 1, 10).unwrap();

        assert_eq!(ideas.len(), 2);
        assert_eq!(ideas[0].title, "Add caching layer");
        assert_eq!(ideas[0].idea_type, IdeaType::Feature);
        assert_eq!(ideas[0].complexity, Complexity::Medium);
        assert_eq!(ideas[0].source_agent_id, agent_id);
        assert_eq!(ideas[0].generation, 1);
        assert_eq!(ideas[0].status, IdeaStatus::Queued);
        assert_eq!(ideas[0].files_likely_affected.len(), 2);

        assert_eq!(ideas[1].title, "Fix null pointer in auth");
        assert_eq!(ideas[1].idea_type, IdeaType::Bug);
        assert_eq!(ideas[1].complexity, Complexity::Small);
    }

    #[test]
    fn test_parse_ideas_bare_array() {
        let agent_id = AgentId::new();
        let json = serde_json::json!([
            {
                "title": "Refactor logging",
                "description": "Use structured logging",
                "type": "refactor",
                "complexity": "small",
                "rationale": "Better observability",
                "files_likely_affected": []
            }
        ]);
        let ideas = parse_ideas_from_json(&json.to_string(), agent_id, 2, 10).unwrap();
        assert_eq!(ideas.len(), 1);
        assert_eq!(ideas[0].title, "Refactor logging");
        assert_eq!(ideas[0].generation, 2);
    }

    #[test]
    fn test_parse_ideas_respects_max_ideas() {
        let agent_id = AgentId::new();
        let json = serde_json::json!({
            "ideas": [
                {"title": "A", "description": "d", "type": "feature", "complexity": "small", "rationale": "r", "files_likely_affected": []},
                {"title": "B", "description": "d", "type": "feature", "complexity": "small", "rationale": "r", "files_likely_affected": []},
                {"title": "C", "description": "d", "type": "feature", "complexity": "small", "rationale": "r", "files_likely_affected": []}
            ]
        });
        let ideas = parse_ideas_from_json(&json.to_string(), agent_id, 1, 2).unwrap();
        assert_eq!(ideas.len(), 2);
    }

    #[test]
    fn test_parse_ideas_invalid_json() {
        let result = parse_ideas_from_json("not json at all", AgentId::new(), 1, 10);
        assert!(result.is_err());
        match result.unwrap_err() {
            IdeationError::ParseError(msg) => {
                assert!(msg.contains("Could not parse"));
            }
            other => panic!("Expected ParseError, got: {other}"),
        }
    }

    // -- run_ideation integration tests --

    #[tokio::test]
    async fn test_run_ideation_with_mock() {
        let agent_a = test_agent("optimizer-a");
        let agent_b = test_agent("optimizer-b");
        let agent_a_id = agent_a.id;
        let agent_b_id = agent_b.id;

        let ideas_a = serde_json::json!({
            "ideas": [
                {
                    "title": "Add caching",
                    "description": "Cache queries",
                    "type": "feature",
                    "complexity": "medium",
                    "rationale": "Faster",
                    "files_likely_affected": ["src/db.rs"]
                }
            ]
        });
        let ideas_b = serde_json::json!({
            "ideas": [
                {
                    "title": "Add caching",
                    "description": "Cache database queries",
                    "type": "feature",
                    "complexity": "medium",
                    "rationale": "Lower latency",
                    "files_likely_affected": ["src/db.rs"]
                },
                {
                    "title": "Fix memory leak",
                    "description": "Close unused connections",
                    "type": "bugfix",
                    "complexity": "small",
                    "rationale": "Prevents OOM",
                    "files_likely_affected": ["src/conn.rs"]
                }
            ]
        });

        // Both agents share the same mock client (via Arc inside run_ideation).
        // The mock has 2 responses; each agent consumes one.
        let mock_client = MockApiClient::new(vec![
            mock_text_response(&ideas_a.to_string()),
            mock_text_response(&ideas_b.to_string()),
        ]);

        let config = IdeationConfig {
            max_agents: 5,
            max_ideas_per_agent: 3,
            dedup_threshold: 0.7,
            ..Default::default()
        };

        let output = run_ideation(
            mock_client,
            BudgetConfig::unlimited(),
            vec![agent_a, agent_b],
            test_context(),
            config,
        )
        .await
        .unwrap();

        // Both agents should be listed.
        assert_eq!(output.agents_used.len(), 2);
        assert!(output.agents_used.contains(&agent_a_id));
        assert!(output.agents_used.contains(&agent_b_id));

        // "Add caching" appears in both outputs. Jaccard("Add caching", "Add caching") = 1.0
        // which exceeds the 0.7 threshold, so it should be deduped.
        // Result: "Add caching" + "Fix memory leak" = 2 ideas.
        assert_eq!(
            output.ideas.len(),
            2,
            "Expected 2 ideas after dedup, got {}: {:?}",
            output.ideas.len(),
            output.ideas.iter().map(|i| &i.title).collect::<Vec<_>>()
        );
        let titles: Vec<&str> = output.ideas.iter().map(|i| i.title.as_str()).collect();
        assert!(titles.contains(&"Add caching"));
        assert!(titles.contains(&"Fix memory leak"));
    }

    #[tokio::test]
    async fn test_run_ideation_no_agents() {
        let mock_client = MockApiClient::new(vec![]);
        let config = IdeationConfig::default();
        let output = run_ideation(
            mock_client,
            BudgetConfig::unlimited(),
            vec![],
            test_context(),
            config,
        )
        .await
        .unwrap();
        assert!(output.ideas.is_empty());
        assert!(output.agents_used.is_empty());
    }

    #[tokio::test]
    async fn test_run_ideation_agent_failure_skipped() {
        // Agent produces invalid JSON -> parse error is logged and skipped.
        let agent = test_agent("bad-agent");
        let mock_client =
            MockApiClient::new(vec![mock_text_response("I have no JSON for you.")]);

        let config = IdeationConfig::default();
        let output = run_ideation(
            mock_client,
            BudgetConfig::unlimited(),
            vec![agent],
            test_context(),
            config,
        )
        .await
        .unwrap();

        assert!(output.ideas.is_empty());
        assert_eq!(output.agents_used.len(), 1);
    }
}
