use crate::budget::BudgetConfig;
use crate::loop_engine::{AgentLoopEngine, AgentLoopResult, ApiClient, LoopError};
use crate::tools::Tool;
use evolver_core::db::{FailureRecord, ProjectDb};
use evolver_core::types::FailureInsights;
use serde::{Deserialize, Serialize};
use thiserror::Error;

const DEFAULT_MIN_FAILURES_THRESHOLD: usize = 10;

pub const SYSTEM_PROMPT: &str = "\
You are a Failure Analyst Agent. Your job is to analyze a history of failed improvement attempts \
and identify recurring patterns, problematic dependencies, and actionable recommendations.

You will be given a list of failure records. For each, you have the idea_id, reason, and details.

Analyze the failures and produce a JSON object with this exact structure:
{
  \"anti_patterns\": [
    {
      \"description\": \"string\",
      \"occurrences\": number,
      \"affected_files\": [\"string\"],
      \"advice\": \"string\"
    }
  ],
  \"dependency_map\": [
    {
      \"source_module\": \"string\",
      \"affected_module\": \"string\",
      \"failure_count\": number,
      \"description\": \"string\"
    }
  ],
  \"recommendations\": [
    {
      \"title\": \"string\",
      \"description\": \"string\",
      \"rationale\": \"string\"
    }
  ]
}

Use the provided tools to read relevant source files if you need more context about the failures. \
Output ONLY the JSON object, no markdown fences or extra text.";

#[derive(Debug, Error)]
pub enum FailureAnalystError {
    #[error("Agent loop error: {0}")]
    Loop(#[from] LoopError),
    #[error("Database error: {0}")]
    Db(#[from] evolver_core::db::DbError),
    #[error("Failed to parse insights: {0}")]
    Parse(#[from] serde_json::Error),
}

/// Result from the failure analyst. Either full insights from Claude analysis
/// or raw failure records if there aren't enough to warrant analysis.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FailureAnalystResult {
    Insights(FailureInsights),
    InsufficientData {
        failures: Vec<RawFailure>,
        threshold: usize,
    },
}

/// Simplified failure record for serialization (mirrors FailureRecord but owned).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawFailure {
    pub idea_id: String,
    pub reason: String,
    pub details: String,
}

impl From<&FailureRecord> for RawFailure {
    fn from(r: &FailureRecord) -> Self {
        Self {
            idea_id: r.idea_id.clone(),
            reason: r.reason.clone(),
            details: r.details.clone(),
        }
    }
}

pub struct FailureAnalystConfig {
    pub min_failures_threshold: usize,
    pub budget: BudgetConfig,
    pub model: String,
}

impl Default for FailureAnalystConfig {
    fn default() -> Self {
        Self {
            min_failures_threshold: DEFAULT_MIN_FAILURES_THRESHOLD,
            budget: BudgetConfig::default(),
            model: "claude-sonnet-4-5-20250929".to_string(),
        }
    }
}

/// Run the failure analyst agent.
///
/// Reads failure records from the DB. If below threshold, returns raw failures.
/// Otherwise, sends the failure history to Claude for pattern mining.
pub async fn run_failure_analyst<C: ApiClient>(
    client: C,
    tools: Vec<Box<dyn Tool>>,
    db: &ProjectDb,
    config: FailureAnalystConfig,
) -> Result<(FailureAnalystResult, Option<AgentLoopResult>), FailureAnalystError> {
    let failures = db.list_failure_records()?;

    if failures.len() < config.min_failures_threshold {
        let raw: Vec<RawFailure> = failures.iter().map(RawFailure::from).collect();
        return Ok((
            FailureAnalystResult::InsufficientData {
                failures: raw,
                threshold: config.min_failures_threshold,
            },
            None,
        ));
    }

    // Build the user message with failure data
    let failure_data: Vec<serde_json::Value> = failures
        .iter()
        .map(|f| {
            serde_json::json!({
                "idea_id": f.idea_id,
                "reason": f.reason,
                "details": f.details,
                "created_at": f.created_at,
            })
        })
        .collect();

    let user_message = format!(
        "Analyze these {} failure records and identify patterns:\n\n{}",
        failures.len(),
        serde_json::to_string_pretty(&failure_data).unwrap_or_default()
    );

    let engine = AgentLoopEngine::new(client, tools, config.budget)
        .with_model(&config.model);
    let loop_result = engine.run(&user_message, Some(SYSTEM_PROMPT)).await?;

    // Parse the response as FailureInsights JSON
    let text = loop_result.final_text.trim();
    // Strip markdown fences if present
    let json_str = if text.starts_with("```") {
        let inner = text
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        inner
    } else {
        text
    };

    let insights: FailureInsights = serde_json::from_str(json_str)?;

    Ok((FailureAnalystResult::Insights(insights), Some(loop_result)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loop_engine::testing::*;

    fn test_db_with_failures(count: usize) -> ProjectDb {
        let db = ProjectDb::open_in_memory().unwrap();
        for i in 0..count {
            let idea_id = evolver_core::types::IdeaId::new();
            db.insert_failure_record(
                &idea_id,
                &format!("Failure reason {i}"),
                &format!("Details for failure {i}: build error in module_{}", i % 3),
            )
            .unwrap();
        }
        db
    }

    #[tokio::test]
    async fn test_insufficient_data_returns_raw() {
        let db = test_db_with_failures(5);
        let mock_client = MockApiClient::new(vec![]); // Should not be called
        let config = FailureAnalystConfig {
            min_failures_threshold: 10,
            ..Default::default()
        };

        let (result, loop_result) =
            run_failure_analyst(mock_client, vec![], &db, config)
                .await
                .unwrap();

        assert!(loop_result.is_none());
        match result {
            FailureAnalystResult::InsufficientData { failures, threshold } => {
                assert_eq!(failures.len(), 5);
                assert_eq!(threshold, 10);
            }
            _ => panic!("Expected InsufficientData"),
        }
    }

    #[tokio::test]
    async fn test_sufficient_data_runs_agent() {
        let db = test_db_with_failures(12);

        let insights_json = serde_json::json!({
            "anti_patterns": [
                {
                    "description": "Repeated build failures in module_0",
                    "occurrences": 4,
                    "affected_files": ["src/module_0/lib.rs"],
                    "advice": "Add pre-build validation for module_0 dependencies"
                }
            ],
            "dependency_map": [
                {
                    "source_module": "module_0",
                    "affected_module": "module_1",
                    "failure_count": 3,
                    "description": "Changes in module_0 frequently break module_1"
                }
            ],
            "recommendations": [
                {
                    "title": "Add integration tests for module boundaries",
                    "description": "Create tests that verify cross-module contracts",
                    "rationale": "60% of failures involve cross-module breakage"
                }
            ]
        });

        let mock_client =
            MockApiClient::new(vec![mock_text_response(&insights_json.to_string())]);

        let config = FailureAnalystConfig {
            min_failures_threshold: 10,
            budget: BudgetConfig::unlimited(),
            ..Default::default()
        };

        let (result, loop_result) =
            run_failure_analyst(mock_client, vec![], &db, config)
                .await
                .unwrap();

        assert!(loop_result.is_some());
        match result {
            FailureAnalystResult::Insights(insights) => {
                assert_eq!(insights.anti_patterns.len(), 1);
                assert_eq!(insights.anti_patterns[0].occurrences, 4);
                assert_eq!(insights.dependency_map.len(), 1);
                assert_eq!(insights.recommendations.len(), 1);
                assert_eq!(
                    insights.recommendations[0].title,
                    "Add integration tests for module boundaries"
                );
            }
            _ => panic!("Expected Insights"),
        }
    }

    #[tokio::test]
    async fn test_zero_threshold_always_analyzes() {
        let db = test_db_with_failures(3);

        let insights_json = serde_json::json!({
            "anti_patterns": [],
            "dependency_map": [],
            "recommendations": [
                {
                    "title": "Improve error messages",
                    "description": "Make build errors more actionable",
                    "rationale": "Current errors are too generic"
                }
            ]
        });

        let mock_client =
            MockApiClient::new(vec![mock_text_response(&insights_json.to_string())]);

        let config = FailureAnalystConfig {
            min_failures_threshold: 0,
            budget: BudgetConfig::unlimited(),
            ..Default::default()
        };

        let (result, _) = run_failure_analyst(mock_client, vec![], &db, config)
            .await
            .unwrap();

        match result {
            FailureAnalystResult::Insights(insights) => {
                assert_eq!(insights.recommendations.len(), 1);
            }
            _ => panic!("Expected Insights even with few failures when threshold is 0"),
        }
    }

    #[tokio::test]
    async fn test_handles_markdown_fenced_response() {
        let db = test_db_with_failures(15);

        let json_body = serde_json::json!({
            "anti_patterns": [],
            "dependency_map": [],
            "recommendations": []
        });
        let fenced = format!("```json\n{}\n```", json_body);

        let mock_client = MockApiClient::new(vec![mock_text_response(&fenced)]);

        let config = FailureAnalystConfig {
            min_failures_threshold: 10,
            budget: BudgetConfig::unlimited(),
            ..Default::default()
        };

        let (result, _) = run_failure_analyst(mock_client, vec![], &db, config)
            .await
            .unwrap();

        match result {
            FailureAnalystResult::Insights(insights) => {
                assert!(insights.anti_patterns.is_empty());
                assert!(insights.dependency_map.is_empty());
                assert!(insights.recommendations.is_empty());
            }
            _ => panic!("Expected Insights"),
        }
    }
}
