use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::Add;
use std::path::PathBuf;
use uuid::Uuid;

// --- IDs ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IdeaId(Uuid);

impl IdeaId {
    pub fn new() -> Self { Self(Uuid::new_v4()) }
    pub fn as_str(&self) -> String { self.0.to_string() }
}

impl fmt::Display for IdeaId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AgentId(Uuid);

impl AgentId {
    pub fn new() -> Self { Self(Uuid::new_v4()) }
    pub fn as_str(&self) -> String { self.0.to_string() }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GenerationId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MutationId(Uuid);

impl MutationId {
    pub fn new() -> Self { Self(Uuid::new_v4()) }
}

// --- Enums ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Phase {
    Idle = 0,
    Discovering = 1,
    Researching = 2,
    MiningFailures = 3,
    Ideating = 4,
    Allocating = 5,
    Executing = 6,
    Validating = 7,
    Evaluating = 8,
    Reviewing = 9,
    EvolvingAgents = 10,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IdeaStatus {
    Queued,
    Executing,
    Validating,
    Evaluating,
    MergePending,
    Merged,
    Failed,
}

impl IdeaStatus {
    pub fn can_transition_to(&self, target: &IdeaStatus) -> bool {
        matches!(
            (self, target),
            (IdeaStatus::Queued, IdeaStatus::Executing)
                | (IdeaStatus::Executing, IdeaStatus::Validating)
                | (IdeaStatus::Executing, IdeaStatus::Failed)
                | (IdeaStatus::Validating, IdeaStatus::Evaluating)
                | (IdeaStatus::Validating, IdeaStatus::Failed)
                | (IdeaStatus::Evaluating, IdeaStatus::Merged)
                | (IdeaStatus::Evaluating, IdeaStatus::Failed)
                | (IdeaStatus::Evaluating, IdeaStatus::MergePending)
                | (IdeaStatus::MergePending, IdeaStatus::Merged)
                | (IdeaStatus::MergePending, IdeaStatus::Failed)
                | (IdeaStatus::Merged, IdeaStatus::MergePending) // rollback on merge failure
                | (IdeaStatus::Failed, IdeaStatus::Queued)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MergeMode {
    Auto,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteeringAxis {
    pub axis: String,
    pub weight: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IdeaType {
    Bug,
    Feature,
    Refactor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Complexity {
    Small,
    Medium,
    Large,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pool {
    Explore,
    Exploit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkerStatus {
    Running,
    Succeeded,
    Failed,
    TimedOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentRole {
    Discovery,
    Research,
    FailureAnalyst,
    Ideation,
    Implementation,
    IntegrationTester,
    ChaosTester,
    SimulatedUser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentStatus {
    Active,
    Retired,
    Archived,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillLevel {
    Novice,
    Intermediate,
    Expert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MutationType {
    PromptTweak,
    ToolChange,
    ParamAdjust,
    Crossover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Comparison {
    Better,
    Same,
    Worse,
}

// --- Structs ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Idea {
    pub id: IdeaId,
    pub title: String,
    pub description: String,
    pub idea_type: IdeaType,
    pub complexity: Complexity,
    pub rationale: String,
    pub files_likely_affected: Vec<PathBuf>,
    pub status: IdeaStatus,
    pub pool: Pool,
    pub source_agent_id: AgentId,
    pub generation: u32,
    pub scores: Option<EvaluationScores>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub user_priority: i32,
    #[serde(default = "default_source")]
    pub source: String,
}

fn default_source() -> String { "agent".to_string() }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvaluationScores {
    pub implementation_score: f32,
    pub quality_score: f32,
    pub usefulness_score: f32,
    pub mission_score: f32,
    pub aggregate_score: f32,
    pub feedback: String,
    pub comparison: Comparison,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerState {
    pub idea_id: IdeaId,
    pub agent_id: AgentId,
    pub status: WorkerStatus,
    pub worktree_path: PathBuf,
    pub attempts: u32,
    pub token_usage: TokenUsage,
    pub started_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
}

impl Add for TokenUsage {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        TokenUsage {
            input_tokens: self.input_tokens + rhs.input_tokens,
            output_tokens: self.output_tokens + rhs.output_tokens,
            cost_usd: self.cost_usd + rhs.cost_usd,
        }
    }
}

impl Default for TokenUsage {
    fn default() -> Self {
        TokenUsage { input_tokens: 0, output_tokens: 0, cost_usd: 0.0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Generation {
    pub id: u32,
    pub phase: Phase,
    pub ideas: Vec<IdeaId>,
    pub explore_exploit_ratio: (f32, f32),
    pub discovery_axes: Vec<ImprovementAxis>,
    pub research_brief: Option<KnowledgeBrief>,
    pub failure_insights: Option<FailureInsights>,
    pub started_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImprovementAxis {
    pub name: String,
    pub description: String,
    pub relevance: f32,
    pub current_state: String,
    pub directions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeBrief {
    pub findings: Vec<ResearchFinding>,
    pub synthesis: String,
    pub generated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResearchFinding {
    pub topic: String,
    pub axis: String,
    pub summary: String,
    pub source_url: String,
    pub relevance_score: f32,
    pub actionable_insights: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureInsights {
    pub anti_patterns: Vec<AntiPattern>,
    pub dependency_map: Vec<DependencyHotspot>,
    pub recommendations: Vec<Recommendation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntiPattern {
    pub description: String,
    pub occurrences: u32,
    pub affected_files: Vec<PathBuf>,
    pub advice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyHotspot {
    pub source_module: String,
    pub affected_module: String,
    pub failure_count: u32,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recommendation {
    pub title: String,
    pub description: String,
    pub rationale: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentDefinition {
    pub id: AgentId,
    pub name: String,
    pub generation: u32,
    pub parent_id: Option<AgentId>,
    pub role: AgentRole,
    pub system_prompt: String,
    pub tool_set: Vec<String>,
    pub model: String,
    pub temperature: f32,
    pub max_turns: u32,
    pub timeout_seconds: u32,
    pub origin_project: Option<String>,
    pub origin_domain: Vec<String>,
    pub origin_tech_stack: Vec<String>,
    pub total_invocations: u32,
    pub success_rate: f32,
    pub avg_quality_score: f32,
    pub avg_cost_per_invocation: f64,
    pub ideas_merged_count: u32,
    pub status: AgentStatus,
    pub created_at: DateTime<Utc>,
    pub last_invoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mutation {
    pub id: MutationId,
    pub parent_agent_id: AgentId,
    pub child_agent_id: AgentId,
    pub mutation_type: MutationType,
    pub description: String,
    pub diff: String,
    pub generation: u32,
    pub created_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_idea_status_transitions() {
        let valid_transitions = vec![
            (IdeaStatus::Queued, IdeaStatus::Executing),
            (IdeaStatus::Executing, IdeaStatus::Validating),
            (IdeaStatus::Executing, IdeaStatus::Failed),
            (IdeaStatus::Validating, IdeaStatus::Evaluating),
            (IdeaStatus::Validating, IdeaStatus::Failed),
            (IdeaStatus::Evaluating, IdeaStatus::Merged),
            (IdeaStatus::Evaluating, IdeaStatus::Failed),
            (IdeaStatus::Evaluating, IdeaStatus::MergePending),
            (IdeaStatus::MergePending, IdeaStatus::Merged),
            (IdeaStatus::MergePending, IdeaStatus::Failed),
            (IdeaStatus::Failed, IdeaStatus::Queued),
        ];
        for (from, to) in valid_transitions {
            assert!(from.can_transition_to(&to), "{from:?} -> {to:?} should be valid");
        }
    }

    #[test]
    fn test_idea_status_invalid_transitions() {
        assert!(!IdeaStatus::Queued.can_transition_to(&IdeaStatus::Merged));
        assert!(!IdeaStatus::Failed.can_transition_to(&IdeaStatus::Executing));
        assert!(!IdeaStatus::Merged.can_transition_to(&IdeaStatus::Failed));
    }

    #[test]
    fn test_idea_status_merge_pending_transitions() {
        assert!(IdeaStatus::Evaluating.can_transition_to(&IdeaStatus::MergePending));
        assert!(IdeaStatus::MergePending.can_transition_to(&IdeaStatus::Merged));
        assert!(IdeaStatus::MergePending.can_transition_to(&IdeaStatus::Failed));
        assert!(IdeaStatus::Failed.can_transition_to(&IdeaStatus::Queued));
    }

    #[test]
    fn test_phase_ordering() {
        assert!(Phase::Discovering < Phase::Researching);
        assert!(Phase::Researching < Phase::MiningFailures);
        assert!(Phase::MiningFailures < Phase::Ideating);
    }

    #[test]
    fn test_idea_serialization_roundtrip() {
        let idea = Idea {
            id: IdeaId::new(),
            title: "Add caching".to_string(),
            description: "Cache DB queries".to_string(),
            idea_type: IdeaType::Feature,
            complexity: Complexity::Medium,
            rationale: "Reduces latency".to_string(),
            files_likely_affected: vec!["src/db.rs".into()],
            status: IdeaStatus::Queued,
            pool: Pool::Exploit,
            source_agent_id: AgentId::new(),
            generation: 1,
            scores: None,
            created_at: chrono::Utc::now(),
            user_priority: 0,
            source: "agent".to_string(),
        };
        let json = serde_json::to_string(&idea).unwrap();
        let deserialized: Idea = serde_json::from_str(&json).unwrap();
        assert_eq!(idea.id, deserialized.id);
        assert_eq!(idea.title, deserialized.title);
        assert_eq!(idea.status, deserialized.status);
        assert_eq!(idea.user_priority, deserialized.user_priority);
        assert_eq!(idea.source, deserialized.source);
    }

    #[test]
    fn test_token_usage_accumulation() {
        let a = TokenUsage { input_tokens: 100, output_tokens: 50, cost_usd: 0.01 };
        let b = TokenUsage { input_tokens: 200, output_tokens: 75, cost_usd: 0.02 };
        let total = a + b;
        assert_eq!(total.input_tokens, 300);
        assert_eq!(total.output_tokens, 125);
        assert!((total.cost_usd - 0.03).abs() < f64::EPSILON);
    }
}
