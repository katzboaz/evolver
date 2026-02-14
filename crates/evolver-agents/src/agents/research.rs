use crate::budget::BudgetConfig;
use crate::loop_engine::{AgentLoopEngine, AgentLoopResult, ApiClient, LoopError};
use crate::tools::Tool;
use chrono::Utc;
use evolver_core::types::{ImprovementAxis, KnowledgeBrief, ResearchFinding};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ResearchError {
    #[error("Agent loop failed: {0}")]
    LoopError(#[from] LoopError),
    #[error("Failed to parse research output: {0}")]
    ParseError(String),
}

/// Configuration for the research agent.
#[derive(Debug, Clone)]
pub struct ResearchConfig {
    /// Maximum number of findings to request per improvement axis.
    pub max_findings_per_axis: usize,
}

impl Default for ResearchConfig {
    fn default() -> Self {
        Self {
            max_findings_per_axis: 3,
        }
    }
}

/// Output from the research agent.
#[derive(Debug, Clone)]
pub struct ResearchOutput {
    pub brief: KnowledgeBrief,
    pub loop_result: AgentLoopResult,
}

/// The structured JSON the model is asked to produce.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ResearchResponse {
    findings: Vec<FindingJson>,
    synthesis: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FindingJson {
    topic: String,
    axis: String,
    summary: String,
    #[serde(default)]
    source_url: String,
    relevance_score: f32,
    #[serde(default)]
    actionable_insights: Vec<String>,
}

impl From<FindingJson> for ResearchFinding {
    fn from(f: FindingJson) -> Self {
        ResearchFinding {
            topic: f.topic,
            axis: f.axis,
            summary: f.summary,
            source_url: f.source_url,
            relevance_score: f.relevance_score,
            actionable_insights: f.actionable_insights,
        }
    }
}

const RESEARCH_SYSTEM_PROMPT: &str = r#"You are a Research Agent for an autonomous software evolution system. Your job is to gather external knowledge relevant to the project's improvement axes.

For each improvement axis provided, research best practices, patterns, libraries, and techniques that could help improve the project along that axis.

You have access to tools for reading files and searching the codebase to understand context. Use them to understand the project before researching.

## Your Process:
1. Review the improvement axes provided
2. Use available tools to understand the project context
3. For each axis, identify relevant findings: best practices, libraries, patterns, or techniques
4. Synthesize your findings into actionable knowledge

## Output Format:
After gathering context, respond with a JSON block enclosed in ```json ... ``` containing:

```json
{
  "findings": [
    {
      "topic": "Short topic name",
      "axis": "Name of the improvement axis this relates to",
      "summary": "What was found and why it matters",
      "source_url": "URL source if applicable, or empty string",
      "relevance_score": 0.85,
      "actionable_insights": ["Specific insight 1", "Specific insight 2"]
    }
  ],
  "synthesis": "An overall synthesis paragraph connecting the findings and suggesting a coherent improvement strategy."
}
```

Guidelines:
- Each finding should be specific and actionable
- The `relevance_score` should be a float between 0.0 and 1.0
- Focus on findings that are directly applicable to the project
- Avoid duplicating any existing findings provided in the user prompt
- Provide a coherent synthesis that ties the findings together"#;

/// Run the research agent to gather external knowledge for the given improvement axes.
pub async fn run_research<C: ApiClient>(
    client: C,
    tools: Vec<Box<dyn Tool>>,
    budget: BudgetConfig,
    axes: &[ImprovementAxis],
    existing_findings: &[ResearchFinding],
) -> Result<ResearchOutput, ResearchError> {
    run_research_with_model(client, tools, budget, axes, existing_findings, "claude-sonnet-4-5-20250929").await
}

/// Run the research agent with an explicit model selection.
pub async fn run_research_with_model<C: ApiClient>(
    client: C,
    tools: Vec<Box<dyn Tool>>,
    budget: BudgetConfig,
    axes: &[ImprovementAxis],
    existing_findings: &[ResearchFinding],
    model: &str,
) -> Result<ResearchOutput, ResearchError> {
    let config = ResearchConfig::default();
    let engine = AgentLoopEngine::new(client, tools, budget)
        .with_model(model);

    let user_message = build_user_message(axes, existing_findings, &config);

    let loop_result = engine
        .run(&user_message, Some(RESEARCH_SYSTEM_PROMPT))
        .await?;

    let parsed = parse_research_output(&loop_result.final_text)?;

    let brief = KnowledgeBrief {
        findings: parsed.findings.into_iter().map(Into::into).collect(),
        synthesis: parsed.synthesis,
        generated_at: Utc::now(),
    };

    Ok(ResearchOutput { brief, loop_result })
}

fn build_user_message(
    axes: &[ImprovementAxis],
    existing_findings: &[ResearchFinding],
    config: &ResearchConfig,
) -> String {
    let mut msg = String::new();

    msg.push_str("Research the following improvement axes and gather relevant knowledge.\n\n");

    msg.push_str(&format!(
        "Provide up to {} findings per axis.\n\n",
        config.max_findings_per_axis
    ));

    msg.push_str("## Improvement Axes:\n\n");
    for (i, axis) in axes.iter().enumerate() {
        msg.push_str(&format!(
            "{}. **{}** (relevance: {:.2})\n   {}\n   Current state: {}\n   Directions: {}\n\n",
            i + 1,
            axis.name,
            axis.relevance,
            axis.description,
            axis.current_state,
            axis.directions.join(", ")
        ));
    }

    if !existing_findings.is_empty() {
        msg.push_str("## Existing Findings (skip these topics):\n\n");
        for finding in existing_findings {
            msg.push_str(&format!(
                "- [{}] {}: {}\n",
                finding.axis, finding.topic, finding.summary
            ));
        }
        msg.push('\n');
    }

    msg.push_str(
        "After your analysis, output your findings as a JSON block in the format specified in your system prompt.",
    );
    msg
}

/// Parse the research output JSON from the agent's final text.
fn parse_research_output(text: &str) -> Result<ResearchResponse, ResearchError> {
    // Look for JSON block in ```json ... ``` markers
    if let Some(json_str) = extract_json_block(text) {
        serde_json::from_str::<ResearchResponse>(json_str)
            .map_err(|e| ResearchError::ParseError(format!("JSON parse error: {e}")))
    } else {
        // Try parsing the entire text as JSON (model might not use code fences)
        serde_json::from_str::<ResearchResponse>(text.trim())
            .map_err(|e| ResearchError::ParseError(format!("No JSON block found and raw parse failed: {e}")))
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
    use crate::loop_engine::testing::{
        MockApiClient, MockTool, mock_text_response, mock_tool_use_response,
    };

    fn sample_axes() -> Vec<ImprovementAxis> {
        vec![
            ImprovementAxis {
                name: "Test Coverage".to_string(),
                description: "Unit test coverage is below 60%".to_string(),
                relevance: 0.9,
                current_state: "Only 45% line coverage".to_string(),
                directions: vec![
                    "Add unit tests".to_string(),
                    "Add integration tests".to_string(),
                ],
            },
            ImprovementAxis {
                name: "Error Handling".to_string(),
                description: "Many unwrap() calls in production code".to_string(),
                relevance: 0.85,
                current_state: "47 unwrap() calls".to_string(),
                directions: vec![
                    "Replace unwrap with Result".to_string(),
                    "Add custom error types".to_string(),
                ],
            },
        ]
    }

    fn sample_existing_findings() -> Vec<ResearchFinding> {
        vec![ResearchFinding {
            topic: "Property-based testing".to_string(),
            axis: "Test Coverage".to_string(),
            summary: "Use proptest for generative testing".to_string(),
            source_url: "https://example.com/proptest".to_string(),
            relevance_score: 0.8,
            actionable_insights: vec!["Add proptest dependency".to_string()],
        }]
    }

    fn sample_research_json() -> String {
        serde_json::json!({
            "findings": [
                {
                    "topic": "Mutation Testing",
                    "axis": "Test Coverage",
                    "summary": "Use cargo-mutants to verify test effectiveness",
                    "source_url": "https://github.com/sourcefrog/cargo-mutants",
                    "relevance_score": 0.88,
                    "actionable_insights": [
                        "Install cargo-mutants",
                        "Run mutation testing on critical modules"
                    ]
                },
                {
                    "topic": "thiserror crate",
                    "axis": "Error Handling",
                    "summary": "Use thiserror for ergonomic custom error types",
                    "source_url": "https://docs.rs/thiserror",
                    "relevance_score": 0.92,
                    "actionable_insights": [
                        "Define error enums per module",
                        "Derive Error with thiserror macros"
                    ]
                }
            ],
            "synthesis": "Improving test coverage with mutation testing and adopting thiserror for structured error handling would significantly improve code reliability."
        })
        .to_string()
    }

    #[test]
    fn test_research_config_default() {
        let config = ResearchConfig::default();
        assert_eq!(config.max_findings_per_axis, 3);
    }

    #[test]
    fn test_build_user_message_includes_axes() {
        let axes = sample_axes();
        let config = ResearchConfig::default();
        let msg = build_user_message(&axes, &[], &config);

        assert!(msg.contains("Test Coverage"));
        assert!(msg.contains("Error Handling"));
        assert!(msg.contains("0.90")); // relevance formatted
        assert!(msg.contains("Unit test coverage is below 60%"));
        assert!(msg.contains("Many unwrap() calls in production code"));
        assert!(msg.contains("Add unit tests, Add integration tests"));
        assert!(msg.contains("up to 3 findings per axis"));
        // Should NOT contain existing findings section when empty
        assert!(!msg.contains("Existing Findings"));
    }

    #[test]
    fn test_build_user_message_skips_existing() {
        let axes = sample_axes();
        let existing = sample_existing_findings();
        let config = ResearchConfig::default();
        let msg = build_user_message(&axes, &existing, &config);

        assert!(msg.contains("Existing Findings (skip these topics)"));
        assert!(msg.contains("Property-based testing"));
        assert!(msg.contains("Use proptest for generative testing"));
        assert!(msg.contains("[Test Coverage]"));
    }

    #[test]
    fn test_parse_research_output_json_block() {
        let text = format!(
            "I researched the axes. Here are my findings:\n\n```json\n{}\n```\n\nThese are the key recommendations.",
            sample_research_json()
        );
        let result = parse_research_output(&text).unwrap();
        assert_eq!(result.findings.len(), 2);
        assert_eq!(result.findings[0].topic, "Mutation Testing");
        assert_eq!(result.findings[0].axis, "Test Coverage");
        assert!((result.findings[0].relevance_score - 0.88).abs() < f32::EPSILON);
        assert_eq!(result.findings[0].actionable_insights.len(), 2);
        assert_eq!(result.findings[1].topic, "thiserror crate");
        assert_eq!(result.findings[1].axis, "Error Handling");
        assert!(result.synthesis.contains("mutation testing"));
    }

    #[test]
    fn test_parse_research_output_raw_json() {
        let text = sample_research_json();
        let result = parse_research_output(&text).unwrap();
        assert_eq!(result.findings.len(), 2);
        assert_eq!(result.findings[0].topic, "Mutation Testing");
        assert!(result.synthesis.contains("mutation testing"));
    }

    #[test]
    fn test_parse_research_output_empty_findings() {
        let json = serde_json::json!({
            "findings": [],
            "synthesis": "No relevant findings for the given axes."
        })
        .to_string();

        let text = format!("```json\n{}\n```", json);
        let result = parse_research_output(&text).unwrap();
        assert!(result.findings.is_empty());
        assert_eq!(result.synthesis, "No relevant findings for the given axes.");
    }

    #[test]
    fn test_parse_research_output_invalid_json() {
        let text = "Here is some analysis but no JSON at all.";
        let result = parse_research_output(text);
        assert!(result.is_err());
        match result.unwrap_err() {
            ResearchError::ParseError(msg) => {
                assert!(msg.contains("No JSON block found"));
            }
            other => panic!("Expected ParseError, got: {other}"),
        }
    }

    #[test]
    fn test_finding_json_to_research_finding() {
        let finding_json = FindingJson {
            topic: "Testing".to_string(),
            axis: "Quality".to_string(),
            summary: "Improve test coverage".to_string(),
            source_url: "https://example.com".to_string(),
            relevance_score: 0.75,
            actionable_insights: vec!["Add tests".to_string()],
        };
        let finding: ResearchFinding = finding_json.into();
        assert_eq!(finding.topic, "Testing");
        assert_eq!(finding.axis, "Quality");
        assert_eq!(finding.relevance_score, 0.75);
        assert_eq!(finding.actionable_insights.len(), 1);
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

    #[tokio::test]
    async fn test_run_research_with_mock() {
        let json_output = format!(
            "I've researched the axes. Here are my findings:\n\n```json\n{}\n```",
            sample_research_json()
        );
        let mock_client = MockApiClient::new(vec![
            // First the model uses glob to explore the project
            mock_tool_use_response("glob", serde_json::json!({"pattern": "**/*.rs"})),
            // Then it reads a file for context
            mock_tool_use_response(
                "file_read",
                serde_json::json!({"path": "src/lib.rs"}),
            ),
            // Then it returns its research findings
            mock_text_response(&json_output),
        ]);
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(MockTool::new(
                "glob",
                "src/lib.rs\nsrc/main.rs\nCargo.toml",
            )),
            Box::new(MockTool::new(
                "file_read",
                "fn main() { println!(\"hello\"); }",
            )),
        ];

        let axes = sample_axes();
        let existing = sample_existing_findings();

        let output = run_research(
            mock_client,
            tools,
            BudgetConfig::unlimited(),
            &axes,
            &existing,
        )
        .await
        .unwrap();

        assert_eq!(output.brief.findings.len(), 2);
        assert_eq!(output.brief.findings[0].topic, "Mutation Testing");
        assert_eq!(output.brief.findings[0].axis, "Test Coverage");
        assert_eq!(output.brief.findings[1].topic, "thiserror crate");
        assert_eq!(output.brief.findings[1].axis, "Error Handling");
        assert!(output.brief.synthesis.contains("mutation testing"));
        assert_eq!(output.loop_result.turns, 3);
        // generated_at should be recent
        let now = Utc::now();
        let diff = now - output.brief.generated_at;
        assert!(diff.num_seconds() < 5);
    }

    #[tokio::test]
    async fn test_run_research_immediate_response() {
        let json_output = format!("```json\n{}\n```", sample_research_json());
        let mock_client = MockApiClient::new(vec![mock_text_response(&json_output)]);

        let axes = sample_axes();

        let output = run_research(
            mock_client,
            vec![],
            BudgetConfig::unlimited(),
            &axes,
            &[],
        )
        .await
        .unwrap();

        assert_eq!(output.brief.findings.len(), 2);
        assert_eq!(output.loop_result.turns, 1);
    }

    #[tokio::test]
    async fn test_run_research_handles_parse_failure() {
        let mock_client = MockApiClient::new(vec![mock_text_response(
            "I could not find any relevant research. No JSON here.",
        )]);

        let axes = sample_axes();

        let result = run_research(
            mock_client,
            vec![],
            BudgetConfig::unlimited(),
            &axes,
            &[],
        )
        .await;

        assert!(result.is_err());
        match result.unwrap_err() {
            ResearchError::ParseError(_) => {}
            other => panic!("Expected ParseError, got: {other}"),
        }
    }
}
