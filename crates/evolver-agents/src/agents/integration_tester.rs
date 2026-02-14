use crate::budget::BudgetConfig;
use crate::loop_engine::{AgentLoopEngine, AgentLoopResult, ApiClient, LoopError};
use crate::tools::Tool;
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

// --- Errors ---

#[derive(Debug, Error)]
pub enum IntegrationTestError {
    #[error("Agent loop error: {0}")]
    Loop(#[from] LoopError),
    #[error("Parse error: {0}")]
    Parse(String),
}

// --- Config ---

#[derive(Debug, Clone)]
pub struct IntegrationTestConfig {
    /// Command to run the project's test suite (e.g., "cargo test").
    /// If None, the agent will try to auto-detect the test command.
    pub test_command: Option<String>,
    /// Optional build command to run before tests (e.g., "cargo build").
    pub build_command: Option<String>,
    /// Timeout in seconds for the overall agent run. Default: 300.
    pub timeout_seconds: u64,
}

impl Default for IntegrationTestConfig {
    fn default() -> Self {
        Self {
            test_command: None,
            build_command: None,
            timeout_seconds: 300,
        }
    }
}

// --- Result types ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrationTestResult {
    pub passed: bool,
    pub test_output: String,
    pub build_output: String,
    pub regressions: Vec<String>,
    pub new_tests_passing: Vec<String>,
    pub summary: String,
    #[serde(skip)]
    pub loop_result: Option<AgentLoopResult>,
}

// --- System prompt ---

const INTEGRATION_TEST_SYSTEM_PROMPT: &str = r#"You are an Integration Testing Agent. Your job is to run the project's test suite and build commands in a worktree, compare results against a baseline (if provided), and return a structured verdict.

## Steps:

1. If a build command is provided, run it first. Capture the full build output.
2. Run the test command and capture the full output.
3. If a baseline test output is provided, compare results to identify:
   - **Regressions**: tests that passed in the baseline but fail now.
   - **New passing tests**: tests that were not passing in the baseline but pass now.
4. Determine an overall pass/fail verdict. The verdict is "passed: false" if there are any regressions or if the build/tests fail outright.

## Output Format:

You MUST respond with a JSON block in your final message:

```json
{
  "passed": true,
  "test_output": "full test output here",
  "build_output": "full build output here",
  "regressions": ["test_name_1"],
  "new_tests_passing": ["test_name_2"],
  "summary": "All tests pass, no regressions detected"
}
```

Rules:
- Set "passed" to false if there are ANY regressions or build/test failures.
- "regressions" should list test names that passed before but fail now.
- "new_tests_passing" should list test names that are newly passing.
- "build_output" should be empty string "" if no build command was run.
- Always provide a concise human-readable "summary"."#;

/// Build the user message for the integration test agent.
fn build_user_message(
    worktree_path: &Path,
    config: &IntegrationTestConfig,
    baseline_test_output: Option<&str>,
) -> String {
    let mut msg = format!(
        "Run integration tests in worktree: {}\n",
        worktree_path.display()
    );

    if let Some(test_cmd) = &config.test_command {
        msg.push_str(&format!("\nTest command: `{}`", test_cmd));
    } else {
        msg.push_str("\nNo specific test command provided. Detect and run the project's test suite.");
    }

    if let Some(build_cmd) = &config.build_command {
        msg.push_str(&format!("\nBuild command: `{}`", build_cmd));
    }

    if let Some(baseline) = baseline_test_output {
        msg.push_str(&format!(
            "\n\n## Baseline test output (from main branch):\n```\n{}\n```\n\nCompare your test results against this baseline to identify regressions and newly passing tests.",
            baseline
        ));
    } else {
        msg.push_str("\n\nNo baseline provided. Just run the tests and report results.");
    }

    msg
}

/// Run the integration testing agent.
///
/// Executes the project's test suite (and optionally a build command) in the
/// given worktree, compares against an optional baseline, and returns a
/// structured pass/fail verdict.
pub async fn run_integration_test<C: ApiClient>(
    client: C,
    tools: Vec<Box<dyn Tool>>,
    budget: BudgetConfig,
    worktree_path: &Path,
    config: IntegrationTestConfig,
    baseline_test_output: Option<&str>,
    model: &str,
) -> Result<IntegrationTestResult, IntegrationTestError> {
    let engine = AgentLoopEngine::new(client, tools, budget)
        .with_model(model);

    let user_message = build_user_message(worktree_path, &config, baseline_test_output);

    let timeout_duration = std::time::Duration::from_secs(config.timeout_seconds);

    let loop_result = tokio::time::timeout(
        timeout_duration,
        engine.run(&user_message, Some(INTEGRATION_TEST_SYSTEM_PROMPT)),
    )
    .await
    .map_err(|_| {
        IntegrationTestError::Parse(format!(
            "Agent timed out after {}s",
            config.timeout_seconds
        ))
    })?
    .map_err(IntegrationTestError::Loop)?;

    parse_integration_result(&loop_result)
}

/// Extract a JSON block from the agent's response.
///
/// Tries ```json ... ``` markers first, then falls back to raw `{ ... }`.
fn extract_json_block(text: &str) -> Option<&str> {
    let start_markers = ["```json\n", "```json\r\n"];
    let end_marker = "```";

    for start_marker in &start_markers {
        if let Some(start) = text.find(start_marker) {
            let json_start = start + start_marker.len();
            if let Some(end) = text[json_start..].find(end_marker) {
                return Some(text[json_start..json_start + end].trim());
            }
        }
    }

    // Fallback: try to find a raw JSON object
    if let Some(start) = text.find('{') {
        if let Some(end) = text.rfind('}') {
            if end > start {
                return Some(&text[start..=end]);
            }
        }
    }
    None
}

/// Parse the integration test result from the agent loop output.
pub fn parse_integration_result(
    result: &AgentLoopResult,
) -> Result<IntegrationTestResult, IntegrationTestError> {
    let text = &result.final_text;

    if let Some(json_str) = extract_json_block(text) {
        if let Ok(mut parsed) = serde_json::from_str::<IntegrationTestResult>(json_str) {
            parsed.loop_result = Some(result.clone());
            return Ok(parsed);
        }
    }

    // Fallback: build a result from raw text heuristics
    let text_lower = text.to_lowercase();
    let has_failure = text_lower.contains("fail") || text_lower.contains("error");

    Ok(IntegrationTestResult {
        passed: !has_failure,
        test_output: text.clone(),
        build_output: String::new(),
        regressions: vec![],
        new_tests_passing: vec![],
        summary: if has_failure {
            "Test failures detected (parsed from raw output)".to_string()
        } else {
            "Tests appear to pass (parsed from raw output)".to_string()
        },
        loop_result: Some(result.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loop_engine::testing::{MockApiClient, mock_text_response, mock_tool_use_response};

    fn sample_passing_json() -> String {
        serde_json::json!({
            "passed": true,
            "test_output": "test result: ok. 42 passed; 0 failed; 2 ignored",
            "build_output": "Compiling myproject v0.1.0\n    Finished dev",
            "regressions": [],
            "new_tests_passing": ["test_new_feature"],
            "summary": "All tests pass, no regressions detected. One new test is passing."
        })
        .to_string()
    }

    fn sample_failing_json() -> String {
        serde_json::json!({
            "passed": false,
            "test_output": "test result: FAILED. 38 passed; 4 failed; 0 ignored",
            "build_output": "",
            "regressions": ["test_auth_login", "test_session_expire"],
            "new_tests_passing": [],
            "summary": "2 regressions detected in auth module."
        })
        .to_string()
    }

    #[test]
    fn test_integration_config_default() {
        let config = IntegrationTestConfig::default();
        assert!(config.test_command.is_none());
        assert!(config.build_command.is_none());
        assert_eq!(config.timeout_seconds, 300);
    }

    #[test]
    fn test_parse_passing_result() {
        let json = sample_passing_json();
        let agent_result = AgentLoopResult {
            final_text: format!("Here are the results:\n\n```json\n{json}\n```"),
            turns: 3,
            token_usage: evolver_core::types::TokenUsage::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };
        let result = parse_integration_result(&agent_result).unwrap();
        assert!(result.passed);
        assert!(result.regressions.is_empty());
        assert_eq!(result.new_tests_passing, vec!["test_new_feature"]);
        assert!(result.test_output.contains("42 passed"));
        assert!(result.summary.contains("no regressions"));
        assert_eq!(result.loop_result.as_ref().unwrap().turns, 3);
    }

    #[test]
    fn test_parse_failing_result() {
        let json = sample_failing_json();
        let agent_result = AgentLoopResult {
            final_text: format!("```json\n{json}\n```"),
            turns: 5,
            token_usage: evolver_core::types::TokenUsage::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };
        let result = parse_integration_result(&agent_result).unwrap();
        assert!(!result.passed);
        assert_eq!(result.regressions.len(), 2);
        assert_eq!(result.regressions[0], "test_auth_login");
        assert_eq!(result.regressions[1], "test_session_expire");
        assert!(result.new_tests_passing.is_empty());
        assert!(result.test_output.contains("FAILED"));
        assert!(result.summary.contains("regressions"));
    }

    #[test]
    fn test_parse_result_no_json_block() {
        let agent_result = AgentLoopResult {
            final_text: "I ran the tests and everything passed successfully. No issues found."
                .to_string(),
            turns: 2,
            token_usage: evolver_core::types::TokenUsage::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };
        let result = parse_integration_result(&agent_result).unwrap();
        // No "fail" or "error" in the text, so fallback treats it as passing
        assert!(result.passed);
        assert!(result.regressions.is_empty());
        assert!(result.new_tests_passing.is_empty());
        assert!(result.summary.contains("parsed from raw output"));
    }

    #[test]
    fn test_parse_result_no_json_block_with_failure() {
        let agent_result = AgentLoopResult {
            final_text: "The tests failed due to a compilation error.".to_string(),
            turns: 1,
            token_usage: evolver_core::types::TokenUsage::default(),
            terminated_early: false,
            termination_reason: None,
            tool_calls: vec![],
        };
        let result = parse_integration_result(&agent_result).unwrap();
        assert!(!result.passed);
        assert!(result.summary.contains("failures detected"));
    }

    #[test]
    fn test_extract_json_block() {
        let text = "Some text\n\n```json\n{\"key\": \"value\"}\n```\n\nMore text";
        let extracted = extract_json_block(text).unwrap();
        assert_eq!(extracted, "{\"key\": \"value\"}");
    }

    #[test]
    fn test_extract_json_block_raw_json() {
        let text = "The result is {\"passed\": true}";
        let extracted = extract_json_block(text).unwrap();
        assert_eq!(extracted, "{\"passed\": true}");
    }

    #[test]
    fn test_extract_json_block_no_block() {
        let text = "No JSON block here at all";
        assert!(extract_json_block(text).is_none());
    }

    #[test]
    fn test_build_user_message_no_baseline() {
        let config = IntegrationTestConfig {
            test_command: Some("cargo test".to_string()),
            ..Default::default()
        };
        let msg = build_user_message(Path::new("/tmp/worktree"), &config, None);
        assert!(msg.contains("/tmp/worktree"));
        assert!(msg.contains("cargo test"));
        assert!(msg.contains("No baseline provided"));
    }

    #[test]
    fn test_build_user_message_with_baseline() {
        let config = IntegrationTestConfig {
            test_command: Some("cargo test".to_string()),
            build_command: Some("cargo build".to_string()),
            ..Default::default()
        };
        let baseline = "test result: ok. 20 passed; 0 failed";
        let msg = build_user_message(Path::new("/tmp/wt"), &config, Some(baseline));
        assert!(msg.contains("cargo build"));
        assert!(msg.contains("cargo test"));
        assert!(msg.contains("Baseline test output"));
        assert!(msg.contains("20 passed"));
    }

    #[test]
    fn test_build_user_message_no_test_command() {
        let config = IntegrationTestConfig::default();
        let msg = build_user_message(Path::new("/tmp/wt"), &config, None);
        assert!(msg.contains("Detect and run"));
    }

    #[tokio::test]
    async fn test_run_integration_test_with_mock() {
        let json = sample_passing_json();
        let response_text = format!(
            "I ran the build and tests. Here are my results:\n\n```json\n{json}\n```"
        );
        let mock_client = MockApiClient::new(vec![
            // Agent runs the build command
            mock_tool_use_response("bash", serde_json::json!({"command": "cargo build"})),
            // Agent runs the test command
            mock_tool_use_response("bash", serde_json::json!({"command": "cargo test"})),
            // Agent returns the final verdict
            mock_text_response(&response_text),
        ]);

        let config = IntegrationTestConfig {
            test_command: Some("cargo test".to_string()),
            build_command: Some("cargo build".to_string()),
            timeout_seconds: 60,
        };
        let budget = BudgetConfig {
            max_turns: 20,
            ..BudgetConfig::default()
        };

        let result = run_integration_test(
            mock_client,
            vec![], // tools are handled by the mock client
            budget,
            Path::new("/tmp/test-worktree"),
            config,
            Some("test result: ok. 41 passed; 0 failed"),
            "claude-sonnet-4-5-20250929",
        )
        .await
        .unwrap();

        assert!(result.passed);
        assert!(result.regressions.is_empty());
        assert_eq!(result.new_tests_passing, vec!["test_new_feature"]);
        assert!(result.test_output.contains("42 passed"));
        assert!(result.build_output.contains("Compiling"));
        assert_eq!(result.loop_result.as_ref().unwrap().turns, 3);
    }

    #[tokio::test]
    async fn test_run_integration_test_with_regressions() {
        let json = sample_failing_json();
        let response_text = format!("```json\n{json}\n```");
        let mock_client = MockApiClient::new(vec![
            mock_tool_use_response("bash", serde_json::json!({"command": "cargo test"})),
            mock_text_response(&response_text),
        ]);

        let config = IntegrationTestConfig {
            test_command: Some("cargo test".to_string()),
            ..Default::default()
        };
        let budget = BudgetConfig::default();

        let result = run_integration_test(
            mock_client,
            vec![],
            budget,
            Path::new("/tmp/test-worktree"),
            config,
            Some("test result: ok. 42 passed; 0 failed"),
            "claude-sonnet-4-5-20250929",
        )
        .await
        .unwrap();

        assert!(!result.passed);
        assert_eq!(result.regressions.len(), 2);
        assert!(result.regressions.contains(&"test_auth_login".to_string()));
        assert!(result.regressions.contains(&"test_session_expire".to_string()));
    }

    #[test]
    fn test_integration_result_roundtrip() {
        let result = IntegrationTestResult {
            passed: true,
            test_output: "all good".to_string(),
            build_output: "compiled".to_string(),
            regressions: vec![],
            new_tests_passing: vec!["test_x".to_string()],
            summary: "All clear".to_string(),
            loop_result: None,
        };
        let json = serde_json::to_string(&result).unwrap();
        let parsed: IntegrationTestResult = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.passed, result.passed);
        assert_eq!(parsed.new_tests_passing, result.new_tests_passing);
        assert!(parsed.loop_result.is_none()); // skipped in serde
    }
}
