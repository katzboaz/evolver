use evolver_agents::budget::BudgetConfig;
use evolver_agents::loop_engine::{AgentLoopEngine, ApiClient};
use evolver_core::db::ProjectDb;
use evolver_core::types::IdeaStatus;
use evolver_registry::registry::Registry;

use crate::git::GitManager;

/// Generate an AI-powered narrative history report using Claude.
///
/// Gathers data from the project DB, agent registry, and git log, then sends
/// everything to a cost-effective model to produce a comprehensive report.
pub async fn generate_history_report<C: ApiClient + Clone>(
    client: C,
    db: &ProjectDb,
    registry: &Registry,
    git: &GitManager,
    format: &str,
) -> anyhow::Result<String> {
    // Gather data
    let ideas = db.list_all_ideas().unwrap_or_default();
    let failures = db.list_failure_records().unwrap_or_default();
    let agents = registry.list_all_agents().unwrap_or_default();

    // Get git log (last 50 commits)
    let git_log = std::process::Command::new("git")
        .args([
            "log",
            "--oneline",
            "--date=short",
            "--format=%h %ad %s",
            "-50",
        ])
        .current_dir(git.project_path())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();

    // Get evolver branches
    let evolver_branches = std::process::Command::new("git")
        .args(["branch", "-a"])
        .current_dir(git.project_path())
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| l.contains("evolver/"))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();

    // Build summary stats
    let total_ideas = ideas.len();
    let merged = ideas
        .iter()
        .filter(|i| i.status == IdeaStatus::Merged)
        .count();
    let failed = ideas
        .iter()
        .filter(|i| i.status == IdeaStatus::Failed)
        .count();

    // Serialize ideas (last 20) as simple text since FailureRecord doesn't derive Serialize
    let ideas_summary: String = ideas
        .iter()
        .rev()
        .take(20)
        .map(|i| {
            format!(
                "- [{}] {} ({:?}) - {:?} - {}",
                i.id, i.title, i.status, i.idea_type, i.description
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let failures_summary: String = failures
        .iter()
        .take(20)
        .map(|f| {
            format!(
                "- idea={} reason={} details={} at={}",
                f.idea_id, f.reason, f.details, f.created_at
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let branches_str = if evolver_branches.is_empty() {
        "none".to_string()
    } else {
        evolver_branches
    };

    let prompt = format!(
        r#"Generate a comprehensive history report in {format} format.

=== Project Stats ===
Total ideas: {total_ideas}
Merged: {merged}
Failed: {failed}
Active agents: {agent_count}

=== Git Log (last 50 commits) ===
{git_log}

=== Evolver Branches ===
{branches_str}

=== Ideas (last 20) ===
{ideas_summary}

=== Failures (last 20) ===
{failures_summary}

Generate a report with these sections:
1. Executive Summary - total runs, success rate, cumulative impact
2. Timeline - runs with dates, ideas attempted, outcomes
3. Merged Improvements - every merged idea with description
4. Failed Attempts - patterns in failures
5. Category Breakdown - bugs vs features vs refactors
6. Cost & Efficiency - cost per idea, trending
7. Recommendations - what to focus on next

Be concrete and data-driven. Reference actual commit hashes where possible."#,
        agent_count = agents.len(),
    );

    let budget = BudgetConfig {
        max_turns: 3,
        max_cost_usd: 0.5,
        ..BudgetConfig::default()
    };

    let engine = AgentLoopEngine::new(client, vec![], budget)
        .with_model("claude-sonnet-4-5-20250929");

    let system_prompt = "You are a technical report writer. Generate clear, data-driven reports \
                         about software evolution progress. Output only the report content.";

    let result = engine.run(&prompt, Some(system_prompt)).await?;
    Ok(result.final_text)
}

/// Generate a basic stats summary without calling the AI.
/// Used for the HTTP endpoint (which doesn't have an ApiClient) and offline CLI.
pub fn generate_basic_stats(db: &ProjectDb, format: &str) -> String {
    let ideas = db.list_all_ideas().unwrap_or_default();
    let failures = db.list_failure_records().unwrap_or_default();

    let total = ideas.len();
    let merged = ideas
        .iter()
        .filter(|i| i.status == IdeaStatus::Merged)
        .count();
    let failed = ideas
        .iter()
        .filter(|i| i.status == IdeaStatus::Failed)
        .count();
    let queued = ideas
        .iter()
        .filter(|i| i.status == IdeaStatus::Queued)
        .count();
    let executing = ideas
        .iter()
        .filter(|i| i.status == IdeaStatus::Executing)
        .count();

    match format {
        "html" => {
            format!(
                r#"<html><body>
<h1>Evolution History</h1>
<table>
<tr><td>Total ideas</td><td>{total}</td></tr>
<tr><td>Merged</td><td>{merged}</td></tr>
<tr><td>Failed</td><td>{failed}</td></tr>
<tr><td>Queued</td><td>{queued}</td></tr>
<tr><td>Executing</td><td>{executing}</td></tr>
<tr><td>Failure records</td><td>{failure_count}</td></tr>
</table>
</body></html>"#,
                failure_count = failures.len(),
            )
        }
        _ => {
            // Default to markdown
            format!(
                "# Evolution History\n\n\
                 | Metric | Count |\n\
                 |--------|-------|\n\
                 | Total ideas | {total} |\n\
                 | Merged | {merged} |\n\
                 | Failed | {failed} |\n\
                 | Queued | {queued} |\n\
                 | Executing | {executing} |\n\
                 | Failure records | {failure_count} |\n",
                failure_count = failures.len(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use evolver_core::db::ProjectDb;
    use evolver_core::types::*;
    use evolver_registry::registry::Registry;

    fn seed_db_with_ideas(db: &ProjectDb) {
        let ideas = vec![
            ("Feature A", IdeaType::Feature, IdeaStatus::Merged),
            ("Bug fix B", IdeaType::Bug, IdeaStatus::Failed),
            ("Refactor C", IdeaType::Refactor, IdeaStatus::Queued),
            ("Feature D", IdeaType::Feature, IdeaStatus::Merged),
            ("Bug fix E", IdeaType::Bug, IdeaStatus::Executing),
        ];

        for (title, idea_type, status) in ideas {
            let idea = Idea {
                id: IdeaId::new(),
                title: title.to_string(),
                description: format!("Description of {}", title),
                idea_type,
                complexity: Complexity::Small,
                rationale: "Testing".to_string(),
                files_likely_affected: vec![],
                status,
                pool: Pool::Exploit,
                source_agent_id: AgentId::new(),
                generation: 1,
                scores: None,
                created_at: chrono::Utc::now(),
                user_priority: 0,
                source: "agent".to_string(),
            };
            db.insert_idea(&idea).unwrap();
        }
    }

    #[test]
    fn test_basic_stats_markdown() {
        let db = ProjectDb::open_in_memory().unwrap();
        seed_db_with_ideas(&db);

        let report = generate_basic_stats(&db, "md");

        assert!(report.contains("# Evolution History"));
        assert!(report.contains("Total ideas | 5"));
        assert!(report.contains("Merged | 2"));
        assert!(report.contains("Failed | 1"));
        assert!(report.contains("Queued | 1"));
        assert!(report.contains("Executing | 1"));
    }

    #[test]
    fn test_basic_stats_html() {
        let db = ProjectDb::open_in_memory().unwrap();
        seed_db_with_ideas(&db);

        let report = generate_basic_stats(&db, "html");

        assert!(report.contains("<h1>Evolution History</h1>"));
        assert!(report.contains("<td>5</td>")); // total
        assert!(report.contains("<td>2</td>")); // merged
    }

    #[test]
    fn test_basic_stats_empty_db() {
        let db = ProjectDb::open_in_memory().unwrap();

        let report = generate_basic_stats(&db, "md");

        assert!(report.contains("Total ideas | 0"));
        assert!(report.contains("Merged | 0"));
        assert!(report.contains("Failed | 0"));
    }

    #[test]
    fn test_basic_stats_with_failures() {
        let db = ProjectDb::open_in_memory().unwrap();
        let idea_id = IdeaId::new();
        db.insert_failure_record(&idea_id, "build_error", "Compilation failed")
            .unwrap();
        db.insert_failure_record(&idea_id, "test_error", "Test suite failed")
            .unwrap();

        let report = generate_basic_stats(&db, "md");

        assert!(report.contains("Failure records | 2"));
    }

    #[test]
    fn test_basic_stats_default_format_is_markdown() {
        let db = ProjectDb::open_in_memory().unwrap();
        let report = generate_basic_stats(&db, "unknown_format");
        assert!(report.contains("# Evolution History"));
    }

    // Test that generate_history_report compiles with the right signature.
    // We can't run it without a real API client, but we verify the data
    // gathering logic works by testing generate_basic_stats above.
    #[test]
    fn test_registry_data_gathering() {
        let registry = Registry::open_in_memory().unwrap();
        let agents = registry.list_all_agents().unwrap();
        assert!(agents.is_empty());
    }
}
