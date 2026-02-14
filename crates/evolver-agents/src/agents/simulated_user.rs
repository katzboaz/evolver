use std::path::Path;

use anyhow::{Context, Result};
use evolver_core::types::{Comparison, EvaluationScores};

use crate::budget::BudgetConfig;
use crate::loop_engine::{AgentLoopEngine, AgentLoopResult, ApiClient};
use crate::tools::bash::BashTool;
use crate::tools::file_read::FileReadTool;
use crate::tools::Tool;

/// Configuration for a simulated user persona.
#[derive(Debug, Clone)]
pub struct UserPersona {
    pub name: String,
    pub description: String,
    pub mission: String,
    pub workflow_tasks: Vec<String>,
}

/// Runs a simulated user evaluation of changes in a worktree.
///
/// The simulated user adopts the given persona and evaluates the change
/// across a 4-level pyramid:
///   1. Implementation - Does it compile, run, and not break existing tests?
///   2. Quality - Is the code well-structured, readable, and maintainable?
///   3. Usefulness - Does it actually solve a real problem or improve things?
///   4. Mission - Does it align with the project's mission and vision?
///
/// Returns `EvaluationScores` with scores (0.0-1.0) at each level plus
/// an aggregate score and textual feedback.
pub async fn run_simulated_user<C: ApiClient + Clone>(
    client: C,
    persona: &UserPersona,
    worktree_path: &Path,
    diff: &str,
    budget: BudgetConfig,
    model: &str,
) -> Result<SimulatedUserOutput> {
    let followup_client = client.clone();

    let tools: Vec<Box<dyn Tool>> = vec![
        Box::new(BashTool::new(worktree_path.to_path_buf())),
        Box::new(FileReadTool::new(worktree_path.to_path_buf())),
    ];

    let system_prompt = build_system_prompt(persona);
    let user_message = build_user_message(persona, diff);

    let engine = AgentLoopEngine::new(client, tools, budget)
        .with_model(model);
    let result = engine
        .run(&user_message, Some(&system_prompt))
        .await
        .map_err(|e| anyhow::anyhow!("agent loop failed: {e}"))?;

    // Try to parse scores from the agent's final text
    let scores = match parse_evaluation_scores(&result) {
        Ok(scores) => scores,
        Err(first_err) => {
            // Agent didn't output clean JSON in final text (common after multi-turn tool use).
            // Make a single follow-up API call to extract the scores.
            tracing::warn!(
                "Evaluation JSON not found in final text, attempting follow-up extraction: {first_err}"
            );
            extract_scores_with_followup(&followup_client, &result.final_text, model)
                .await
                .context("follow-up extraction also failed")?
        }
    };

    Ok(SimulatedUserOutput {
        scores,
        agent_result: result,
    })
}

/// When the evaluation agent doesn't include the JSON block in its final text,
/// make a single cheap API call to extract the scores from the agent's output.
async fn extract_scores_with_followup<C: ApiClient>(
    client: &C,
    agent_output: &str,
    model: &str,
) -> Result<EvaluationScores> {
    use crate::api::{ContentBlock, Message, MessagesRequest};

    let request = MessagesRequest {
        model: model.to_string(),
        max_tokens: 1024,
        system: Some(
            "You extract evaluation scores from text. Output ONLY a JSON object, nothing else."
                .to_string(),
        ),
        messages: vec![Message {
            role: "user".to_string(),
            content: vec![ContentBlock::Text {
                text: format!(
                    r#"Extract the evaluation scores from the following agent output and return ONLY a JSON object with these exact fields:
- implementation_score (number 0.0-1.0)
- quality_score (number 0.0-1.0)
- usefulness_score (number 0.0-1.0)
- mission_score (number 0.0-1.0)
- comparison ("better", "same", or "worse")
- feedback (string with the evaluation summary)

If the agent did not provide explicit scores, infer reasonable scores from its commentary.

Agent output:
{agent_output}"#
                ),
            }],
        }],
        tools: vec![],
        stream: false,
    };

    let response = client
        .send_messages(&request)
        .await
        .map_err(|e| anyhow::anyhow!("follow-up extraction API call failed: {e}"))?;

    let text = response.text();

    let json_str =
        extract_json_block(&text).context("follow-up extraction did not produce valid JSON")?;

    let raw: serde_json::Value =
        serde_json::from_str(&json_str).context("failed to parse follow-up extraction JSON")?;

    let implementation_score = raw["implementation_score"]
        .as_f64()
        .context("missing implementation_score in follow-up")? as f32;
    let quality_score = raw["quality_score"]
        .as_f64()
        .context("missing quality_score in follow-up")? as f32;
    let usefulness_score = raw["usefulness_score"]
        .as_f64()
        .context("missing usefulness_score in follow-up")? as f32;
    let mission_score = raw["mission_score"]
        .as_f64()
        .context("missing mission_score in follow-up")? as f32;

    let comparison_str = raw["comparison"]
        .as_str()
        .context("missing comparison in follow-up")?;
    let comparison = match comparison_str {
        "better" => Comparison::Better,
        "worse" => Comparison::Worse,
        _ => Comparison::Same,
    };

    let feedback = raw["feedback"].as_str().unwrap_or("").to_string();

    let aggregate_score =
        (implementation_score + quality_score + usefulness_score + mission_score) / 4.0;

    Ok(EvaluationScores {
        implementation_score,
        quality_score,
        usefulness_score,
        mission_score,
        aggregate_score,
        feedback,
        comparison,
    })
}

/// Output from the simulated user agent.
#[derive(Debug)]
pub struct SimulatedUserOutput {
    pub scores: EvaluationScores,
    pub agent_result: AgentLoopResult,
}

fn build_system_prompt(persona: &UserPersona) -> String {
    format!(
        r#"You are {name}, a simulated user persona.

{description}

Your mission: {mission}

You evaluate code changes across a 4-level evaluation pyramid.

IMPORTANT: Be efficient with your turns. The diff is provided to you directly.
- Use at most 2-3 tool calls to spot-check key files if needed.
- Do NOT exhaustively explore the entire codebase.
- Focus on evaluating the diff provided, not re-discovering the project structure.
- You MUST output your JSON evaluation within your FINAL response.

Your FINAL message MUST end with a JSON block in exactly this format:

```json
{{
  "implementation_score": <0.0-1.0>,
  "quality_score": <0.0-1.0>,
  "usefulness_score": <0.0-1.0>,
  "mission_score": <0.0-1.0>,
  "comparison": "<better|same|worse>",
  "feedback": "<your detailed feedback>"
}}
```

Scoring guidelines:
- implementation_score: Does it compile? Do tests pass? Does it not break existing functionality?
- quality_score: Is the code well-structured, readable, documented, and maintainable?
- usefulness_score: Does this change solve a real problem? Is it genuinely useful?
- mission_score: Does this change align with the project mission and vision?
- comparison: Is the codebase better, the same, or worse after this change?
- feedback: Detailed explanation of your evaluation across all levels.

Be rigorous and honest. Do not inflate scores."#,
        name = persona.name,
        description = persona.description,
        mission = persona.mission,
    )
}

fn build_user_message(persona: &UserPersona, diff: &str) -> String {
    let workflow_section = if persona.workflow_tasks.is_empty() {
        String::new()
    } else {
        let tasks: String = persona
            .workflow_tasks
            .iter()
            .enumerate()
            .map(|(i, t)| format!("{}. {}", i + 1, t))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "\n\nPlease also attempt these workflow tasks to verify the change works end-to-end:\n{tasks}"
        )
    };

    format!(
        r#"Please evaluate the following code change. Use the bash and file_read tools to explore the worktree and understand the change in context.

Here is the diff:

```diff
{diff}
```{workflow_section}

After your investigation, provide your evaluation as a JSON block."#
    )
}

/// Parse the evaluation scores JSON from the agent's final text output.
pub fn parse_evaluation_scores(result: &AgentLoopResult) -> Result<EvaluationScores> {
    let text = &result.final_text;

    // Find JSON block in the output (may be wrapped in ```json ... ```)
    let json_str = extract_json_block(text)
        .context("could not find evaluation JSON block in agent output")?;

    let raw: serde_json::Value =
        serde_json::from_str(&json_str).context("failed to parse evaluation JSON")?;

    let implementation_score = raw["implementation_score"]
        .as_f64()
        .context("missing implementation_score")? as f32;
    let quality_score = raw["quality_score"]
        .as_f64()
        .context("missing quality_score")? as f32;
    let usefulness_score = raw["usefulness_score"]
        .as_f64()
        .context("missing usefulness_score")? as f32;
    let mission_score = raw["mission_score"]
        .as_f64()
        .context("missing mission_score")? as f32;

    let comparison_str = raw["comparison"]
        .as_str()
        .context("missing comparison")?;
    let comparison = match comparison_str {
        "better" => Comparison::Better,
        "worse" => Comparison::Worse,
        _ => Comparison::Same,
    };

    let feedback = raw["feedback"]
        .as_str()
        .unwrap_or("")
        .to_string();

    let aggregate_score =
        (implementation_score + quality_score + usefulness_score + mission_score) / 4.0;

    Ok(EvaluationScores {
        implementation_score,
        quality_score,
        usefulness_score,
        mission_score,
        aggregate_score,
        feedback,
        comparison,
    })
}

/// Extract a JSON object from text that may contain markdown code fences.
fn extract_json_block(text: &str) -> Option<String> {
    // Try to find ```json ... ``` block first
    if let Some(start) = text.find("```json") {
        let after_fence = &text[start + 7..];
        if let Some(end) = after_fence.find("```") {
            return Some(after_fence[..end].trim().to_string());
        }
    }

    // Try to find ``` ... ``` block containing JSON
    if let Some(start) = text.find("```") {
        let after_fence = &text[start + 3..];
        if let Some(end) = after_fence.find("```") {
            let candidate = after_fence[..end].trim();
            if candidate.starts_with('{') {
                return Some(candidate.to_string());
            }
        }
    }

    // Try to find a raw JSON object
    let trimmed = text.trim();
    if let Some(start) = trimmed.find('{') {
        if let Some(end) = trimmed.rfind('}') {
            if end > start {
                let candidate = &trimmed[start..=end];
                // Quick validation
                if serde_json::from_str::<serde_json::Value>(candidate).is_ok() {
                    return Some(candidate.to_string());
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use crate::budget::BudgetConfig;
    use crate::api::MessagesResponse;
    use crate::loop_engine::testing::{mock_text_response, MockApiClient};

    fn test_persona() -> UserPersona {
        UserPersona {
            name: "Alice".to_string(),
            description: "A senior developer focused on code quality.".to_string(),
            mission: "Build a reliable, maintainable CLI tool.".to_string(),
            workflow_tasks: vec![
                "Run the tests".to_string(),
                "Check for regressions".to_string(),
            ],
        }
    }

    #[test]
    fn test_parse_evaluation_scores_from_json_block() {
        let json_output = r#"After reviewing the code, here is my evaluation:

```json
{
  "implementation_score": 0.9,
  "quality_score": 0.8,
  "usefulness_score": 0.7,
  "mission_score": 0.85,
  "comparison": "better",
  "feedback": "Well-structured change that improves the codebase."
}
```"#;

        let result = AgentLoopResult {
            final_text: json_output.to_string(),
            turns: 1,
            token_usage: Default::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };

        let scores = parse_evaluation_scores(&result).unwrap();
        assert!((scores.implementation_score - 0.9).abs() < f32::EPSILON);
        assert!((scores.quality_score - 0.8).abs() < f32::EPSILON);
        assert!((scores.usefulness_score - 0.7).abs() < f32::EPSILON);
        assert!((scores.mission_score - 0.85).abs() < f32::EPSILON);
        assert!(matches!(scores.comparison, Comparison::Better));
        assert_eq!(
            scores.feedback,
            "Well-structured change that improves the codebase."
        );
        // Aggregate = (0.9 + 0.8 + 0.7 + 0.85) / 4 = 0.8125
        assert!((scores.aggregate_score - 0.8125).abs() < 0.001);
    }

    #[test]
    fn test_parse_evaluation_scores_raw_json() {
        let json_output = r#"{
  "implementation_score": 0.5,
  "quality_score": 0.6,
  "usefulness_score": 0.4,
  "mission_score": 0.3,
  "comparison": "worse",
  "feedback": "The change introduces bugs."
}"#;

        let result = AgentLoopResult {
            final_text: json_output.to_string(),
            turns: 1,
            token_usage: Default::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };

        let scores = parse_evaluation_scores(&result).unwrap();
        assert!((scores.implementation_score - 0.5).abs() < f32::EPSILON);
        assert!(matches!(scores.comparison, Comparison::Worse));
    }

    #[test]
    fn test_parse_evaluation_scores_same_comparison() {
        let json_output = r#"```json
{
  "implementation_score": 0.7,
  "quality_score": 0.7,
  "usefulness_score": 0.7,
  "mission_score": 0.7,
  "comparison": "same",
  "feedback": "No significant impact."
}
```"#;

        let result = AgentLoopResult {
            final_text: json_output.to_string(),
            turns: 1,
            token_usage: Default::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };

        let scores = parse_evaluation_scores(&result).unwrap();
        assert!(matches!(scores.comparison, Comparison::Same));
    }

    #[test]
    fn test_parse_evaluation_scores_missing_field_fails() {
        let json_output = r#"{"implementation_score": 0.5}"#;
        let result = AgentLoopResult {
            final_text: json_output.to_string(),
            turns: 1,
            token_usage: Default::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };
        assert!(parse_evaluation_scores(&result).is_err());
    }

    #[test]
    fn test_parse_evaluation_scores_no_json_fails() {
        let result = AgentLoopResult {
            final_text: "No JSON here at all.".to_string(),
            turns: 1,
            token_usage: Default::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };
        assert!(parse_evaluation_scores(&result).is_err());
    }

    #[test]
    fn test_build_system_prompt_contains_persona() {
        let persona = test_persona();
        let prompt = build_system_prompt(&persona);
        assert!(prompt.contains("Alice"));
        assert!(prompt.contains("senior developer"));
        assert!(prompt.contains("reliable, maintainable CLI tool"));
        assert!(prompt.contains("implementation_score"));
        assert!(prompt.contains("quality_score"));
        assert!(prompt.contains("usefulness_score"));
        assert!(prompt.contains("mission_score"));
    }

    #[test]
    fn test_build_user_message_contains_diff_and_tasks() {
        let persona = test_persona();
        let msg = build_user_message(&persona, "+fn new_feature() {}");
        assert!(msg.contains("+fn new_feature() {}"));
        assert!(msg.contains("Run the tests"));
        assert!(msg.contains("Check for regressions"));
    }

    #[test]
    fn test_build_user_message_no_workflow_tasks() {
        let persona = UserPersona {
            name: "Bob".to_string(),
            description: "A user".to_string(),
            mission: "Use the tool".to_string(),
            workflow_tasks: vec![],
        };
        let msg = build_user_message(&persona, "+code");
        assert!(!msg.contains("workflow tasks"));
    }

    #[tokio::test]
    async fn test_run_simulated_user_with_mock() {
        let mock_response = mock_text_response(
            r#"I've reviewed the changes. Here's my evaluation:

```json
{
  "implementation_score": 0.85,
  "quality_score": 0.75,
  "usefulness_score": 0.9,
  "mission_score": 0.8,
  "comparison": "better",
  "feedback": "Good improvement to error handling."
}
```"#,
        );

        let client = MockApiClient::new(vec![mock_response]);
        let persona = test_persona();
        let worktree = PathBuf::from("/tmp");

        let output = run_simulated_user(
            client,
            &persona,
            &worktree,
            "+fn handle_error() {}",
            BudgetConfig::unlimited(),
            "claude-sonnet-4-5-20250929",
        )
        .await
        .unwrap();

        assert!((output.scores.implementation_score - 0.85).abs() < f32::EPSILON);
        assert!((output.scores.quality_score - 0.75).abs() < f32::EPSILON);
        assert!((output.scores.usefulness_score - 0.9).abs() < f32::EPSILON);
        assert!((output.scores.mission_score - 0.8).abs() < f32::EPSILON);
        assert!(matches!(output.scores.comparison, Comparison::Better));
        assert_eq!(
            output.scores.feedback,
            "Good improvement to error handling."
        );
    }

    #[test]
    fn test_extract_json_block_variants() {
        // ```json ... ```
        let input = "text\n```json\n{\"a\": 1}\n```\nmore";
        assert_eq!(extract_json_block(input), Some("{\"a\": 1}".to_string()));

        // ``` ... ``` with JSON
        let input = "text\n```\n{\"a\": 1}\n```\n";
        assert_eq!(extract_json_block(input), Some("{\"a\": 1}".to_string()));

        // Raw JSON
        let input = "some text {\"a\": 1} more text";
        assert_eq!(extract_json_block(input), Some("{\"a\": 1}".to_string()));

        // No JSON
        assert_eq!(extract_json_block("no json here"), None);
    }

    #[tokio::test]
    async fn test_run_simulated_user_followup_extraction() {
        // First response: agent uses tools and gives a text summary without JSON
        let tool_use_response = MessagesResponse {
            id: "msg_1".to_string(),
            content: vec![crate::api::ContentBlock::Text {
                text: "I've reviewed the code changes thoroughly. The implementation looks solid with good test coverage. The code quality is high and it aligns well with the project mission. Overall this is a clear improvement.".to_string(),
            }],
            stop_reason: Some("end_turn".to_string()),
            usage: crate::api::Usage {
                input_tokens: 500,
                output_tokens: 100,
            },
        };

        // Second response: the follow-up extraction call returns clean JSON
        let extraction_response = mock_text_response(
            r#"{"implementation_score": 0.9, "quality_score": 0.85, "usefulness_score": 0.8, "mission_score": 0.75, "comparison": "better", "feedback": "Solid improvement with good test coverage."}"#,
        );

        let client = MockApiClient::new(vec![tool_use_response, extraction_response]);
        let persona = test_persona();
        let worktree = PathBuf::from("/tmp");

        let output = run_simulated_user(
            client,
            &persona,
            &worktree,
            "+fn handle_error() {}",
            BudgetConfig::unlimited(),
            "claude-sonnet-4-5-20250929",
        )
        .await
        .unwrap();

        assert!((output.scores.implementation_score - 0.9).abs() < f32::EPSILON);
        assert!((output.scores.quality_score - 0.85).abs() < f32::EPSILON);
        assert!((output.scores.usefulness_score - 0.8).abs() < f32::EPSILON);
        assert!((output.scores.mission_score - 0.75).abs() < f32::EPSILON);
        assert!(matches!(output.scores.comparison, Comparison::Better));
    }

    #[test]
    fn test_pyramid_levels_are_all_scored() {
        // Verify that all 4 pyramid levels are required
        let cases = vec![
            (r#"{"quality_score":0.5,"usefulness_score":0.5,"mission_score":0.5,"comparison":"same","feedback":"x"}"#, true),   // missing implementation
            (r#"{"implementation_score":0.5,"usefulness_score":0.5,"mission_score":0.5,"comparison":"same","feedback":"x"}"#, true), // missing quality
            (r#"{"implementation_score":0.5,"quality_score":0.5,"mission_score":0.5,"comparison":"same","feedback":"x"}"#, true),   // missing usefulness
            (r#"{"implementation_score":0.5,"quality_score":0.5,"usefulness_score":0.5,"comparison":"same","feedback":"x"}"#, true),// missing mission
        ];

        for (json, should_fail) in cases {
            let result = AgentLoopResult {
                final_text: json.to_string(),
                turns: 1,
                token_usage: Default::default(),
                terminated_early: false,
                termination_reason: None,
                tool_calls: vec![],
            };
            if should_fail {
                assert!(parse_evaluation_scores(&result).is_err(), "should fail for: {json}");
            }
        }
    }
}
