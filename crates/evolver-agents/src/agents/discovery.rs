use crate::budget::BudgetConfig;
use crate::loop_engine::{AgentLoopEngine, AgentLoopResult, ApiClient};
use crate::tools::Tool;
use evolver_core::types::ImprovementAxis;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DiscoveryError {
    #[error("Agent loop failed: {0}")]
    LoopError(#[from] crate::loop_engine::LoopError),
    #[error("Failed to parse discovery output: {0}")]
    ParseError(String),
}

/// Output from the discovery agent.
#[derive(Debug, Clone)]
pub struct DiscoveryOutput {
    pub axes: Vec<ImprovementAxis>,
    pub agent_suggestions: Vec<AgentSuggestion>,
    pub loop_result: AgentLoopResult,
}

/// A suggestion for a new agent persona to register.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSuggestion {
    pub name: String,
    pub role: String,
    pub system_prompt_summary: String,
    pub tool_set: Vec<String>,
    pub specialization: String,
}

/// The structured JSON the model is asked to produce.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiscoveryResponse {
    axes: Vec<AxisJson>,
    #[serde(default)]
    agent_suggestions: Vec<AgentSuggestion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AxisJson {
    name: String,
    description: String,
    relevance: f32,
    current_state: String,
    directions: Vec<String>,
}

impl From<AxisJson> for ImprovementAxis {
    fn from(a: AxisJson) -> Self {
        ImprovementAxis {
            name: a.name,
            description: a.description,
            relevance: a.relevance,
            current_state: a.current_state,
            directions: a.directions,
        }
    }
}

const DISCOVERY_SYSTEM_PROMPT: &str = r#"You are a Discovery Agent for an autonomous software evolution system. Your job is to analyze a software project and identify improvement axes — areas where the project could be meaningfully improved.

You have access to read-only tools: file_read, glob, and grep. Use them to gather context about the project.

## Your Process:
1. Read the project's README, CLAUDE.md, or similar documentation files
2. Explore the directory structure using glob
3. Look at recent git history patterns
4. Identify test and build commands
5. Analyze code quality patterns

## Output Format:
After gathering context, respond with a JSON block enclosed in ```json ... ``` containing:

```json
{
  "axes": [
    {
      "name": "Short axis name",
      "description": "Detailed description of the improvement area",
      "relevance": 0.9,
      "current_state": "Description of current state",
      "directions": ["Direction 1", "Direction 2"]
    }
  ],
  "agent_suggestions": []
}
```

Identify 3-7 improvement axes. Each axis should be:
- Actionable (a developer could work on it)
- Specific (not vague like "make it better")
- Measurable (progress can be verified)

If the `suggest_agents` flag is set in the user prompt, also populate `agent_suggestions` with specialized agent personas that could work on the identified axes.

The `relevance` field should be a float between 0.0 and 1.0 indicating how impactful improving this axis would be."#;

/// Configuration for the discovery agent.
#[derive(Debug, Clone)]
pub struct DiscoveryConfig {
    pub project_path: String,
    pub suggest_agents: bool,
    pub budget: BudgetConfig,
    pub model: String,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            project_path: ".".to_string(),
            suggest_agents: false,
            budget: BudgetConfig {
                max_turns: 15,
                ..BudgetConfig::default()
            },
            model: "claude-sonnet-4-5-20250514".to_string(),
        }
    }
}

/// Run the discovery agent to identify improvement axes.
pub async fn run_discovery<C: ApiClient>(
    client: C,
    tools: Vec<Box<dyn Tool>>,
    config: &DiscoveryConfig,
) -> Result<DiscoveryOutput, DiscoveryError> {
    let engine = AgentLoopEngine::new(client, tools, config.budget.clone())
        .with_model(&config.model);

    let user_message = build_user_message(config);

    let loop_result = engine
        .run(&user_message, Some(DISCOVERY_SYSTEM_PROMPT))
        .await?;

    let parsed = parse_discovery_output(&loop_result.final_text)?;

    Ok(DiscoveryOutput {
        axes: parsed.axes.into_iter().map(Into::into).collect(),
        agent_suggestions: parsed.agent_suggestions,
        loop_result,
    })
}

fn build_user_message(config: &DiscoveryConfig) -> String {
    let mut msg = format!(
        "Analyze the project at path '{}' and identify 3-7 improvement axes.\n\n",
        config.project_path
    );
    msg.push_str("Start by exploring the project structure, reading documentation files, and examining the codebase.\n\n");

    if config.suggest_agents {
        msg.push_str("The agent registry is shallow for this project's domain. Please also suggest specialized agent personas in the `agent_suggestions` field that could work on the identified axes.\n\n");
    }

    msg.push_str("After your analysis, output your findings as a JSON block in the format specified in your system prompt.");
    msg
}

/// Parse the discovery output JSON from the agent's final text.
fn parse_discovery_output(text: &str) -> Result<DiscoveryResponse, DiscoveryError> {
    // Look for JSON block in ```json ... ``` markers
    if let Some(json_str) = extract_json_block(text) {
        serde_json::from_str::<DiscoveryResponse>(json_str)
            .map_err(|e| DiscoveryError::ParseError(format!("JSON parse error: {e}")))
    } else {
        // Try parsing the entire text as JSON (model might not use code fences)
        serde_json::from_str::<DiscoveryResponse>(text.trim())
            .map_err(|e| DiscoveryError::ParseError(format!("No JSON block found and raw parse failed: {e}")))
    }
}

/// Extract the first ```json ... ``` block from text.
fn extract_json_block(text: &str) -> Option<&str> {
    let start_marker = "```json";
    let end_marker = "```";

    let start = text.find(start_marker)?;
    let json_start = start + start_marker.len();
    let remaining = &text[json_start..];
    let end = remaining.find(end_marker)?;
    Some(remaining[..end].trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loop_engine::testing::{MockApiClient, MockTool, mock_text_response, mock_tool_use_response};

    fn sample_discovery_json() -> String {
        serde_json::json!({
            "axes": [
                {
                    "name": "Test Coverage",
                    "description": "Unit test coverage is below 60% for core modules",
                    "relevance": 0.9,
                    "current_state": "Only 45% line coverage in src/core/",
                    "directions": [
                        "Add unit tests for untested functions",
                        "Add integration tests for API endpoints"
                    ]
                },
                {
                    "name": "Error Handling",
                    "description": "Many functions use unwrap() instead of proper error handling",
                    "relevance": 0.85,
                    "current_state": "47 unwrap() calls in production code",
                    "directions": [
                        "Replace unwrap() with Result propagation",
                        "Add custom error types per module"
                    ]
                },
                {
                    "name": "Documentation",
                    "description": "Public API lacks documentation comments",
                    "relevance": 0.6,
                    "current_state": "Only 20% of public items have doc comments",
                    "directions": [
                        "Add rustdoc comments to public types",
                        "Add module-level documentation"
                    ]
                }
            ],
            "agent_suggestions": []
        })
        .to_string()
    }

    fn sample_discovery_json_with_agents() -> String {
        serde_json::json!({
            "axes": [
                {
                    "name": "Performance",
                    "description": "Database queries are unoptimized",
                    "relevance": 0.95,
                    "current_state": "N+1 queries in several endpoints",
                    "directions": ["Add query batching", "Add caching layer"]
                }
            ],
            "agent_suggestions": [
                {
                    "name": "db-optimizer",
                    "role": "Implementation",
                    "system_prompt_summary": "Specializes in database query optimization",
                    "tool_set": ["file_read", "file_edit", "bash", "grep"],
                    "specialization": "SQL and ORM query optimization"
                }
            ]
        })
        .to_string()
    }

    #[test]
    fn test_parse_discovery_output_with_json_block() {
        let text = format!(
            "I analyzed the project. Here are my findings:\n\n```json\n{}\n```\n\nThese are the key areas.",
            sample_discovery_json()
        );
        let result = parse_discovery_output(&text).unwrap();
        assert_eq!(result.axes.len(), 3);
        assert_eq!(result.axes[0].name, "Test Coverage");
        assert_eq!(result.axes[1].name, "Error Handling");
        assert_eq!(result.axes[2].name, "Documentation");
        assert!((result.axes[0].relevance - 0.9).abs() < f32::EPSILON);
        assert_eq!(result.axes[0].directions.len(), 2);
        assert!(result.agent_suggestions.is_empty());
    }

    #[test]
    fn test_parse_discovery_output_raw_json() {
        let text = sample_discovery_json();
        let result = parse_discovery_output(&text).unwrap();
        assert_eq!(result.axes.len(), 3);
    }

    #[test]
    fn test_parse_discovery_output_with_agent_suggestions() {
        let text = format!("```json\n{}\n```", sample_discovery_json_with_agents());
        let result = parse_discovery_output(&text).unwrap();
        assert_eq!(result.axes.len(), 1);
        assert_eq!(result.axes[0].name, "Performance");
        assert_eq!(result.agent_suggestions.len(), 1);
        assert_eq!(result.agent_suggestions[0].name, "db-optimizer");
        assert_eq!(result.agent_suggestions[0].specialization, "SQL and ORM query optimization");
    }

    #[test]
    fn test_parse_discovery_output_invalid_json() {
        let text = "Here are some axes but no JSON block at all.";
        let result = parse_discovery_output(text);
        assert!(result.is_err());
        match result.unwrap_err() {
            DiscoveryError::ParseError(msg) => {
                assert!(msg.contains("No JSON block found"));
            }
            other => panic!("Expected ParseError, got: {other}"),
        }
    }

    #[test]
    fn test_parse_discovery_output_malformed_json_block() {
        let text = "```json\n{not valid json}\n```";
        let result = parse_discovery_output(text);
        assert!(result.is_err());
        match result.unwrap_err() {
            DiscoveryError::ParseError(msg) => {
                assert!(msg.contains("JSON parse error"));
            }
            other => panic!("Expected ParseError, got: {other}"),
        }
    }

    #[test]
    fn test_axis_json_to_improvement_axis() {
        let axis_json = AxisJson {
            name: "Testing".to_string(),
            description: "Improve tests".to_string(),
            relevance: 0.8,
            current_state: "Low coverage".to_string(),
            directions: vec!["Add unit tests".to_string()],
        };
        let axis: ImprovementAxis = axis_json.into();
        assert_eq!(axis.name, "Testing");
        assert_eq!(axis.relevance, 0.8);
    }

    #[test]
    fn test_extract_json_block() {
        let text = "Some text\n```json\n{\"key\": \"value\"}\n```\nMore text";
        let block = extract_json_block(text).unwrap();
        assert_eq!(block, "{\"key\": \"value\"}");
    }

    #[test]
    fn test_extract_json_block_not_found() {
        let text = "No JSON block here";
        assert!(extract_json_block(text).is_none());
    }

    #[test]
    fn test_build_user_message_basic() {
        let config = DiscoveryConfig::default();
        let msg = build_user_message(&config);
        assert!(msg.contains("Analyze the project"));
        assert!(!msg.contains("agent registry is shallow"));
    }

    #[test]
    fn test_build_user_message_with_agent_suggestions() {
        let config = DiscoveryConfig {
            suggest_agents: true,
            ..Default::default()
        };
        let msg = build_user_message(&config);
        assert!(msg.contains("agent registry is shallow"));
        assert!(msg.contains("agent_suggestions"));
    }

    #[tokio::test]
    async fn test_run_discovery_simple() {
        let json_output = format!(
            "I've analyzed the project. Here are my findings:\n\n```json\n{}\n```",
            sample_discovery_json()
        );
        let mock_client = MockApiClient::new(vec![
            // First the model uses glob to explore
            mock_tool_use_response("glob", serde_json::json!({"pattern": "**/*"})),
            // Then it reads README
            mock_tool_use_response("file_read", serde_json::json!({"path": "README.md"})),
            // Then it returns its analysis
            mock_text_response(&json_output),
        ]);
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(MockTool::new("glob", "src/\nsrc/main.rs\nREADME.md\nCargo.toml")),
            Box::new(MockTool::new("file_read", "# My Project\nA sample project.")),
            Box::new(MockTool::new("grep", "no matches")),
        ];
        let config = DiscoveryConfig::default();

        let output = run_discovery(mock_client, tools, &config).await.unwrap();
        assert_eq!(output.axes.len(), 3);
        assert_eq!(output.axes[0].name, "Test Coverage");
        assert_eq!(output.axes[1].name, "Error Handling");
        assert_eq!(output.axes[2].name, "Documentation");
        assert_eq!(output.loop_result.turns, 3);
        assert!(output.agent_suggestions.is_empty());
    }

    #[tokio::test]
    async fn test_run_discovery_with_agent_suggestions() {
        let json_output = format!(
            "```json\n{}\n```",
            sample_discovery_json_with_agents()
        );
        let mock_client = MockApiClient::new(vec![
            mock_text_response(&json_output),
        ]);
        let config = DiscoveryConfig {
            suggest_agents: true,
            ..Default::default()
        };

        let output = run_discovery(mock_client, vec![], &config).await.unwrap();
        assert_eq!(output.axes.len(), 1);
        assert_eq!(output.agent_suggestions.len(), 1);
        assert_eq!(output.agent_suggestions[0].name, "db-optimizer");
    }

    #[tokio::test]
    async fn test_run_discovery_handles_parse_failure() {
        let mock_client = MockApiClient::new(vec![
            mock_text_response("I couldn't find anything useful. No JSON here."),
        ]);
        let config = DiscoveryConfig::default();

        let result = run_discovery(mock_client, vec![], &config).await;
        assert!(result.is_err());
        match result.unwrap_err() {
            DiscoveryError::ParseError(_) => {}
            other => panic!("Expected ParseError, got: {other}"),
        }
    }

    #[test]
    fn test_discovery_config_default() {
        let config = DiscoveryConfig::default();
        assert_eq!(config.project_path, ".");
        assert!(!config.suggest_agents);
        assert_eq!(config.budget.max_turns, 15);
    }
}
