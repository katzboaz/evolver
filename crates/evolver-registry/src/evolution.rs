use chrono::Utc;
use evolver_core::types::{AgentDefinition, AgentId, AgentStatus, MutationType};

// ---------------------------------------------------------------------------
// Data structures
// ---------------------------------------------------------------------------

/// Composite score for a single agent after a generation.
#[derive(Debug, Clone)]
pub struct AgentScore {
    pub agent_id: AgentId,
    pub success_rate: f32,
    pub quality_score: f32,
    pub cost_efficiency: f32,
    pub composite_score: f32,
}

/// Raw results from a generation run, used as input to scoring.
#[derive(Debug, Clone)]
pub struct GenerationResult {
    pub agent_id: AgentId,
    pub ideas_proposed: u32,
    pub ideas_merged: u32,
    pub avg_quality: f32,
    pub total_cost: f64,
}

/// Tunables for the evolutionary process.
#[derive(Debug, Clone)]
pub struct EvolutionConfig {
    /// Bottom percentile of agents that get retired (0.0 - 1.0). Default: 0.3
    pub survival_threshold: f32,
    /// Fraction of survivors that get mutated (0.0 - 1.0). Default: 0.5
    pub mutation_rate: f32,
    /// Weight for quality in composite score. Default: 0.4
    pub quality_weight: f32,
    /// Weight for success rate in composite score. Default: 0.4
    pub success_weight: f32,
    /// Weight for cost efficiency in composite score. Default: 0.2
    pub cost_efficiency_weight: f32,
    /// Maximum population per role. Default: 20
    pub max_population: usize,
}

impl Default for EvolutionConfig {
    fn default() -> Self {
        Self {
            survival_threshold: 0.3,
            mutation_rate: 0.5,
            quality_weight: 0.4,
            success_weight: 0.4,
            cost_efficiency_weight: 0.2,
            max_population: 20,
        }
    }
}

/// Record of a single mutation that was applied.
#[derive(Debug, Clone)]
pub struct MutationRecord {
    pub parent_id: AgentId,
    pub child: AgentDefinition,
    pub mutation_type: MutationType,
}

/// The complete outcome of evolving one generation.
#[derive(Debug, Clone)]
pub struct EvolutionOutcome {
    pub survivors: Vec<AgentId>,
    pub retired: Vec<AgentId>,
    pub mutations: Vec<MutationRecord>,
}

// ---------------------------------------------------------------------------
// Scoring
// ---------------------------------------------------------------------------

/// Compute composite scores for a set of generation results.
///
/// * `success_rate` = ideas_merged / ideas_proposed  (0.0 when ideas_proposed == 0)
/// * `cost_efficiency` = 1.0 - (cost / max_cost).min(1.0)   (1.0 when max_cost == 0)
/// * `composite` = quality_weight * avg_quality + success_weight * success_rate
///                 + cost_efficiency_weight * cost_efficiency
pub fn score_agents(results: &[GenerationResult], config: &EvolutionConfig) -> Vec<AgentScore> {
    if results.is_empty() {
        return Vec::new();
    }

    let max_cost = results
        .iter()
        .map(|r| r.total_cost)
        .fold(0.0_f64, f64::max);

    results
        .iter()
        .map(|r| {
            let success_rate = if r.ideas_proposed == 0 {
                0.0
            } else {
                r.ideas_merged as f32 / r.ideas_proposed as f32
            };

            let cost_efficiency = if max_cost == 0.0 {
                1.0
            } else {
                1.0 - (r.total_cost / max_cost).min(1.0) as f32
            };

            let composite = config.quality_weight * r.avg_quality
                + config.success_weight * success_rate
                + config.cost_efficiency_weight * cost_efficiency;

            AgentScore {
                agent_id: r.agent_id,
                success_rate,
                quality_score: r.avg_quality,
                cost_efficiency,
                composite_score: composite,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Selection
// ---------------------------------------------------------------------------

/// Split agents into survivors and retired based on a percentile threshold.
///
/// Agents whose composite score falls below the `threshold` percentile of all
/// scores are retired. Returns `(survivors, retired)`.
pub fn select_survivors(
    scores: &[AgentScore],
    threshold: f32,
) -> (Vec<AgentId>, Vec<AgentId>) {
    if scores.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let mut survivors = Vec::new();
    let mut retired = Vec::new();

    // Retire exactly floor(threshold * len) agents -- the bottom performers.
    // Sort by composite score ascending and pick the bottom ones.
    let mut indexed: Vec<(usize, f32)> = scores
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.composite_score))
        .collect();
    indexed.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

    let num_to_retire = (scores.len() as f32 * threshold).floor() as usize;

    let retired_indices: std::collections::HashSet<usize> =
        indexed.iter().take(num_to_retire).map(|(i, _)| *i).collect();

    for (i, score) in scores.iter().enumerate() {
        if retired_indices.contains(&i) {
            retired.push(score.agent_id);
        } else {
            survivors.push(score.agent_id);
        }
    }

    (survivors, retired)
}

// ---------------------------------------------------------------------------
// Mutation
// ---------------------------------------------------------------------------

/// Create a mutated child agent from a parent.
///
/// The child receives:
/// - A new `AgentId`
/// - `parent_id` set to the parent's id
/// - `generation` incremented by 1
/// - `status` set to `Active`
/// - All metrics reset to zero
/// - Mutation applied per `MutationType`
pub fn mutate_agent(parent: &AgentDefinition, mutation: MutationType) -> AgentDefinition {
    let new_generation = parent.generation + 1;
    let mut child = AgentDefinition {
        id: AgentId::new(),
        name: format!("{}-v{}", parent.name, new_generation),
        generation: new_generation,
        parent_id: Some(parent.id),
        role: parent.role,
        system_prompt: parent.system_prompt.clone(),
        tool_set: parent.tool_set.clone(),
        model: parent.model.clone(),
        temperature: parent.temperature,
        max_turns: parent.max_turns,
        timeout_seconds: parent.timeout_seconds,
        origin_project: parent.origin_project.clone(),
        origin_domain: parent.origin_domain.clone(),
        origin_tech_stack: parent.origin_tech_stack.clone(),
        // Reset all metrics
        total_invocations: 0,
        success_rate: 0.0,
        avg_quality_score: 0.0,
        avg_cost_per_invocation: 0.0,
        ideas_merged_count: 0,
        status: AgentStatus::Active,
        created_at: Utc::now(),
        last_invoked_at: None,
    };

    match mutation {
        MutationType::PromptTweak => {
            child
                .system_prompt
                .push_str("\n\nFocus more on practical, actionable improvements.");
        }
        MutationType::ToolChange => {
            if child.tool_set.contains(&"web_search".to_string()) {
                // If already has web_search, remove it
                child.tool_set.retain(|t| t != "web_search");
            } else if !child.tool_set.is_empty() {
                // Add web_search
                child.tool_set.push("web_search".to_string());
            } else {
                child.tool_set.push("web_search".to_string());
            }
        }
        MutationType::ParamAdjust => {
            child.temperature = (child.temperature + 0.05).clamp(0.0, 2.0);
            child.max_turns += 5;
        }
        MutationType::Crossover => {
            // Future: combine traits from two parents.
            // For now, same as PromptTweak.
            child
                .system_prompt
                .push_str("\n\nFocus more on practical, actionable improvements.");
        }
    }

    child
}

// ---------------------------------------------------------------------------
// Mutation selection
// ---------------------------------------------------------------------------

/// Decide which survivors should be mutated and what kind of mutation to apply.
///
/// * Top third of survivors (by composite score) -> `PromptTweak`
/// * Middle third -> `ParamAdjust`
/// * Bottom third -> `ToolChange`
///
/// Only `mutation_rate` fraction of survivors are selected (rounded down).
pub fn select_mutations(
    survivors: &[AgentScore],
    mutation_rate: f32,
) -> Vec<(AgentId, MutationType)> {
    if survivors.is_empty() {
        return Vec::new();
    }

    let num_to_mutate = (survivors.len() as f32 * mutation_rate).floor() as usize;
    if num_to_mutate == 0 {
        return Vec::new();
    }

    // Sort by composite score descending
    let mut sorted: Vec<&AgentScore> = survivors.iter().collect();
    sorted.sort_by(|a, b| {
        b.composite_score
            .partial_cmp(&a.composite_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    // Take the top `num_to_mutate` agents and assign mutation types by tier
    let selected = &sorted[..num_to_mutate];
    let third = (selected.len() as f32 / 3.0).ceil() as usize;

    selected
        .iter()
        .enumerate()
        .map(|(i, score)| {
            let mutation = if i < third {
                MutationType::PromptTweak
            } else if i < third * 2 {
                MutationType::ParamAdjust
            } else {
                MutationType::ToolChange
            };
            (score.agent_id, mutation)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Full evolution cycle
// ---------------------------------------------------------------------------

/// Run a complete evolution cycle: score, select survivors, mutate.
///
/// 1. Score all agents using generation results.
/// 2. Split into survivors and retired.
/// 3. Select which survivors to mutate.
/// 4. Create mutated children from the matching parent definitions.
pub fn evolve_generation(
    agents: &[AgentDefinition],
    results: &[GenerationResult],
    config: &EvolutionConfig,
) -> EvolutionOutcome {
    // Step 1: Score
    let scores = score_agents(results, config);

    // Step 2: Select survivors
    let (survivor_ids, retired_ids) = select_survivors(&scores, config.survival_threshold);

    // Step 3: Build a lookup of scores for survivors only
    let survivor_scores: Vec<AgentScore> = scores
        .iter()
        .filter(|s| survivor_ids.contains(&s.agent_id))
        .cloned()
        .collect();

    // Step 4: Select mutations
    let mutation_plan = select_mutations(&survivor_scores, config.mutation_rate);

    // Step 5: Build agent lookup for parents
    let agent_map: std::collections::HashMap<AgentId, &AgentDefinition> =
        agents.iter().map(|a| (a.id, a)).collect();

    // Step 6: Apply mutations
    let mutations: Vec<MutationRecord> = mutation_plan
        .into_iter()
        .filter_map(|(agent_id, mutation_type)| {
            agent_map.get(&agent_id).map(|parent| {
                let child = mutate_agent(parent, mutation_type);
                MutationRecord {
                    parent_id: agent_id,
                    child,
                    mutation_type,
                }
            })
        })
        .collect();

    EvolutionOutcome {
        survivors: survivor_ids,
        retired: retired_ids,
        mutations,
    }
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use evolver_core::types::AgentRole;

    /// Helper: create a test agent with given name and role.
    fn test_agent(name: &str, role: AgentRole) -> AgentDefinition {
        AgentDefinition {
            id: AgentId::new(),
            name: name.to_string(),
            generation: 0,
            parent_id: None,
            role,
            system_prompt: format!("You are a {name}."),
            tool_set: vec!["file_read".to_string(), "grep".to_string()],
            model: "claude-opus-4-5-20250929".to_string(),
            temperature: 0.7,
            max_turns: 50,
            timeout_seconds: 1800,
            origin_project: None,
            origin_domain: vec![],
            origin_tech_stack: vec![],
            total_invocations: 0,
            success_rate: 0.0,
            avg_quality_score: 0.0,
            avg_cost_per_invocation: 0.0,
            ideas_merged_count: 0,
            status: AgentStatus::Active,
            created_at: Utc::now(),
            last_invoked_at: None,
        }
    }

    // -----------------------------------------------------------------------
    // score_agents
    // -----------------------------------------------------------------------

    #[test]
    fn test_score_agents_basic() {
        let config = EvolutionConfig::default();
        let a1 = AgentId::new();
        let a2 = AgentId::new();
        let a3 = AgentId::new();

        let results = vec![
            GenerationResult {
                agent_id: a1,
                ideas_proposed: 10,
                ideas_merged: 8,
                avg_quality: 0.9,
                total_cost: 1.0,
            },
            GenerationResult {
                agent_id: a2,
                ideas_proposed: 10,
                ideas_merged: 5,
                avg_quality: 0.5,
                total_cost: 2.0,
            },
            GenerationResult {
                agent_id: a3,
                ideas_proposed: 10,
                ideas_merged: 2,
                avg_quality: 0.3,
                total_cost: 3.0,
            },
        ];

        let scores = score_agents(&results, &config);
        assert_eq!(scores.len(), 3);

        // a1 should have the highest composite score
        let s1 = scores.iter().find(|s| s.agent_id == a1).unwrap();
        let s2 = scores.iter().find(|s| s.agent_id == a2).unwrap();
        let s3 = scores.iter().find(|s| s.agent_id == a3).unwrap();

        assert!(
            s1.composite_score > s2.composite_score,
            "a1 ({}) should beat a2 ({})",
            s1.composite_score,
            s2.composite_score
        );
        assert!(
            s2.composite_score > s3.composite_score,
            "a2 ({}) should beat a3 ({})",
            s2.composite_score,
            s3.composite_score
        );
    }

    #[test]
    fn test_score_agents_zero_proposals() {
        let config = EvolutionConfig::default();
        let a1 = AgentId::new();

        let results = vec![GenerationResult {
            agent_id: a1,
            ideas_proposed: 0,
            ideas_merged: 0,
            avg_quality: 0.5,
            total_cost: 1.0,
        }];

        let scores = score_agents(&results, &config);
        assert_eq!(scores.len(), 1);
        assert_eq!(scores[0].success_rate, 0.0);
    }

    // -----------------------------------------------------------------------
    // select_survivors
    // -----------------------------------------------------------------------

    #[test]
    fn test_select_survivors() {
        let scores = vec![
            AgentScore {
                agent_id: AgentId::new(),
                success_rate: 0.9,
                quality_score: 0.9,
                cost_efficiency: 0.9,
                composite_score: 0.9,
            },
            AgentScore {
                agent_id: AgentId::new(),
                success_rate: 0.6,
                quality_score: 0.6,
                cost_efficiency: 0.6,
                composite_score: 0.6,
            },
            AgentScore {
                agent_id: AgentId::new(),
                success_rate: 0.5,
                quality_score: 0.5,
                cost_efficiency: 0.5,
                composite_score: 0.5,
            },
            AgentScore {
                agent_id: AgentId::new(),
                success_rate: 0.3,
                quality_score: 0.3,
                cost_efficiency: 0.3,
                composite_score: 0.3,
            },
            AgentScore {
                agent_id: AgentId::new(),
                success_rate: 0.1,
                quality_score: 0.1,
                cost_efficiency: 0.1,
                composite_score: 0.1,
            },
        ];

        // threshold 0.3 -> bottom 30% retired -> floor(5 * 0.3) = 1 retired
        let (survivors, retired) = select_survivors(&scores, 0.3);
        assert_eq!(retired.len(), 1, "bottom 30% of 5 = 1 retired");
        assert_eq!(survivors.len(), 4);

        // The retired one should be the agent with composite_score 0.1
        assert_eq!(retired[0], scores[4].agent_id);
    }

    #[test]
    fn test_select_survivors_all_good() {
        let scores = vec![
            AgentScore {
                agent_id: AgentId::new(),
                success_rate: 0.9,
                quality_score: 0.9,
                cost_efficiency: 0.9,
                composite_score: 0.9,
            },
            AgentScore {
                agent_id: AgentId::new(),
                success_rate: 0.85,
                quality_score: 0.85,
                cost_efficiency: 0.85,
                composite_score: 0.85,
            },
        ];

        // threshold 0.0 -> no one retired
        let (survivors, retired) = select_survivors(&scores, 0.0);
        assert_eq!(retired.len(), 0);
        assert_eq!(survivors.len(), 2);
    }

    // -----------------------------------------------------------------------
    // mutate_agent
    // -----------------------------------------------------------------------

    #[test]
    fn test_mutate_prompt_tweak() {
        let parent = test_agent("optimizer", AgentRole::Ideation);
        let original_prompt = parent.system_prompt.clone();

        let child = mutate_agent(&parent, MutationType::PromptTweak);

        assert_ne!(child.id, parent.id);
        assert_eq!(child.parent_id, Some(parent.id));
        assert_eq!(child.generation, parent.generation + 1);
        assert!(child.system_prompt.contains(&original_prompt));
        assert!(child
            .system_prompt
            .contains("Focus more on practical, actionable improvements."));
        assert_eq!(child.status, AgentStatus::Active);
    }

    #[test]
    fn test_mutate_tool_change() {
        let parent = test_agent("auditor", AgentRole::Ideation);
        assert!(!parent.tool_set.contains(&"web_search".to_string()));

        let child = mutate_agent(&parent, MutationType::ToolChange);

        // Should have added web_search
        assert!(child.tool_set.contains(&"web_search".to_string()));
        assert_eq!(child.parent_id, Some(parent.id));

        // Mutate the child again -- should remove web_search
        let grandchild = mutate_agent(&child, MutationType::ToolChange);
        assert!(!grandchild.tool_set.contains(&"web_search".to_string()));
    }

    #[test]
    fn test_mutate_param_adjust() {
        let parent = test_agent("tuner", AgentRole::Ideation);
        let original_temp = parent.temperature;
        let original_turns = parent.max_turns;

        let child = mutate_agent(&parent, MutationType::ParamAdjust);

        assert!(
            (child.temperature - (original_temp + 0.05)).abs() < f32::EPSILON,
            "temperature should increase by 0.05"
        );
        assert_eq!(child.max_turns, original_turns + 5);
    }

    #[test]
    fn test_mutate_preserves_lineage() {
        let grandparent = test_agent("gp", AgentRole::Ideation);
        let parent = mutate_agent(&grandparent, MutationType::PromptTweak);
        let child = mutate_agent(&parent, MutationType::ParamAdjust);

        assert_eq!(parent.parent_id, Some(grandparent.id));
        assert_eq!(parent.generation, 1);
        assert_eq!(child.parent_id, Some(parent.id));
        assert_eq!(child.generation, 2);
        assert_eq!(child.name, format!("{}-v2", parent.name));
    }

    // -----------------------------------------------------------------------
    // select_mutations
    // -----------------------------------------------------------------------

    #[test]
    fn test_select_mutations_distribution() {
        // 9 survivors so each third has exactly 3
        let scores: Vec<AgentScore> = (0..9)
            .map(|i| AgentScore {
                agent_id: AgentId::new(),
                success_rate: 0.0,
                quality_score: 0.0,
                cost_efficiency: 0.0,
                composite_score: (9 - i) as f32 * 0.1, // descending: 0.9, 0.8, ..., 0.1
            })
            .collect();

        // mutation_rate = 1.0 -> all 9 get mutated
        let mutations = select_mutations(&scores, 1.0);
        assert_eq!(mutations.len(), 9);

        // Top third (indices 0..3) -> PromptTweak
        let prompt_tweaks: Vec<_> = mutations
            .iter()
            .filter(|(_, m)| *m == MutationType::PromptTweak)
            .collect();
        assert!(
            !prompt_tweaks.is_empty(),
            "top performers should get PromptTweak"
        );

        // Middle third -> ParamAdjust
        let param_adjusts: Vec<_> = mutations
            .iter()
            .filter(|(_, m)| *m == MutationType::ParamAdjust)
            .collect();
        assert!(
            !param_adjusts.is_empty(),
            "middle performers should get ParamAdjust"
        );

        // Bottom third -> ToolChange
        let tool_changes: Vec<_> = mutations
            .iter()
            .filter(|(_, m)| *m == MutationType::ToolChange)
            .collect();
        assert!(
            !tool_changes.is_empty(),
            "bottom survivors should get ToolChange"
        );
    }

    // -----------------------------------------------------------------------
    // evolve_generation (full cycle)
    // -----------------------------------------------------------------------

    #[test]
    fn test_evolve_generation_full() {
        let agents: Vec<AgentDefinition> = (0..5)
            .map(|i| test_agent(&format!("agent-{i}"), AgentRole::Ideation))
            .collect();

        let results: Vec<GenerationResult> = agents
            .iter()
            .enumerate()
            .map(|(i, a)| GenerationResult {
                agent_id: a.id,
                ideas_proposed: 10,
                ideas_merged: (i as u32 + 1) * 2, // 2, 4, 6, 8, 10
                avg_quality: (i as f32 + 1.0) * 0.15, // 0.15, 0.30, 0.45, 0.60, 0.75
                total_cost: 5.0 - i as f64,        // 5, 4, 3, 2, 1 (best = cheapest)
            })
            .collect();

        let config = EvolutionConfig {
            survival_threshold: 0.3,
            mutation_rate: 0.5,
            ..Default::default()
        };

        let outcome = evolve_generation(&agents, &results, &config);

        // With 5 agents and 0.3 threshold: floor(5*0.3) = 1 retired
        assert_eq!(outcome.retired.len(), 1, "1 agent should be retired");
        assert_eq!(outcome.survivors.len(), 4, "4 agents should survive");

        // Survivors + retired = total agents
        assert_eq!(outcome.survivors.len() + outcome.retired.len(), 5);

        // Some mutations should have occurred (4 survivors * 0.5 = 2)
        assert_eq!(
            outcome.mutations.len(),
            2,
            "floor(4 * 0.5) = 2 mutations expected"
        );

        // Verify each mutation record is valid
        for record in &outcome.mutations {
            assert!(outcome.survivors.contains(&record.parent_id));
            assert_eq!(record.child.parent_id, Some(record.parent_id));
            assert_eq!(record.child.generation, 1);
            assert_eq!(record.child.total_invocations, 0);
        }
    }

    // -----------------------------------------------------------------------
    // EvolutionConfig default values
    // -----------------------------------------------------------------------

    #[test]
    fn test_evolution_config_default() {
        let config = EvolutionConfig::default();
        assert!((config.survival_threshold - 0.3).abs() < f32::EPSILON);
        assert!((config.mutation_rate - 0.5).abs() < f32::EPSILON);
        assert!((config.quality_weight - 0.4).abs() < f32::EPSILON);
        assert!((config.success_weight - 0.4).abs() < f32::EPSILON);
        assert!((config.cost_efficiency_weight - 0.2).abs() < f32::EPSILON);
        assert_eq!(config.max_population, 20);
    }
}
