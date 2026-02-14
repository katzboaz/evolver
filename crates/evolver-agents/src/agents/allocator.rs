use evolver_core::types::{AgentRole, Complexity, Idea, ImprovementAxis, Pool};

/// Configuration for the allocation controller.
#[derive(Debug, Clone)]
pub struct AllocationConfig {
    /// Target ratio of explore ideas (0.0 to 1.0). Default 0.3 = 30% explore.
    pub explore_ratio: f32,
    /// Maximum number of ideas to select per generation.
    pub max_ideas: usize,
    /// Enable adaptive ratio adjustment based on recent generation stats.
    pub adaptive: bool,
    /// How many recent generations to consider for adaptive adjustment.
    pub adaptive_window: usize,
}

impl Default for AllocationConfig {
    fn default() -> Self {
        Self {
            explore_ratio: 0.3,
            max_ideas: 10,
            adaptive: false,
            adaptive_window: 5,
        }
    }
}

/// Statistics from a past generation, used for adaptive ratio adjustment.
#[derive(Debug, Clone)]
pub struct GenerationStats {
    pub generation: u32,
    pub explore_count: u32,
    pub exploit_count: u32,
    pub explore_success_rate: f32,
    pub exploit_success_rate: f32,
    pub explore_avg_quality: f32,
    pub exploit_avg_quality: f32,
}

/// Context about an agent that produced an idea, used for classification.
#[derive(Debug, Clone)]
pub struct AgentContext {
    pub agent_id: evolver_core::types::AgentId,
    pub role: AgentRole,
    pub success_rate: f32,
}

/// An idea tagged with its pool classification and a priority score.
#[derive(Debug, Clone)]
pub struct AllocatedIdea {
    pub idea: Idea,
    pub pool: Pool,
    pub priority_score: f32,
}

/// Result of running the allocation controller.
#[derive(Debug, Clone)]
pub struct AllocationResult {
    pub selected: Vec<AllocatedIdea>,
    pub explore_count: usize,
    pub exploit_count: usize,
    pub effective_ratio: (f32, f32),
    pub ratio_adjusted: bool,
}

/// The allocation controller classifies ideas into explore/exploit pools
/// and selects a balanced set based on the configured ratio.
pub struct AllocationController {
    config: AllocationConfig,
}

impl AllocationController {
    pub fn new(config: AllocationConfig) -> Self {
        Self { config }
    }

    /// Classify a single idea as explore or exploit.
    ///
    /// Explore signals:
    /// - High complexity (Large)
    /// - Novel improvement axis (high relevance score matching idea description)
    /// - Source agent has a "lateral thinker" role (Discovery, Research)
    /// - Low source agent success rate (experimental agents)
    pub fn classify(
        &self,
        idea: &Idea,
        axes: &[ImprovementAxis],
        agent_ctx: Option<&AgentContext>,
    ) -> Pool {
        let mut explore_score: f32 = 0.0;

        // High complexity leans toward explore
        match idea.complexity {
            Complexity::Large => explore_score += 0.4,
            Complexity::Medium => explore_score += 0.1,
            Complexity::Small => {}
        }

        // Novel axis: check if the idea references a high-relevance axis
        let touches_novel_axis = axes.iter().any(|ax| {
            ax.relevance > 0.7
                && idea
                    .description
                    .to_lowercase()
                    .contains(&ax.name.to_lowercase())
        });
        if touches_novel_axis {
            explore_score += 0.3;
        }

        // Agent role: lateral thinkers lean explore
        if let Some(ctx) = agent_ctx {
            match ctx.role {
                AgentRole::Discovery | AgentRole::Research => {
                    explore_score += 0.2;
                }
                AgentRole::FailureAnalyst => {
                    explore_score += 0.1;
                }
                _ => {}
            }

            // Low success rate agents are more experimental
            if ctx.success_rate < 0.3 {
                explore_score += 0.1;
            }
        }

        if explore_score >= 0.5 {
            Pool::Explore
        } else {
            Pool::Exploit
        }
    }

    /// Compute an adjusted explore ratio based on recent generation stats.
    /// If explore is outperforming exploit, increase the explore ratio (and vice versa).
    pub fn adaptive_ratio(&self, recent_stats: &[GenerationStats]) -> f32 {
        if recent_stats.is_empty() {
            return self.config.explore_ratio;
        }

        let total_explore_quality: f32 =
            recent_stats.iter().map(|s| s.explore_avg_quality).sum();
        let total_exploit_quality: f32 =
            recent_stats.iter().map(|s| s.exploit_avg_quality).sum();
        let n = recent_stats.len() as f32;

        let avg_explore = total_explore_quality / n;
        let avg_exploit = total_exploit_quality / n;

        let base = self.config.explore_ratio;

        if avg_explore + avg_exploit == 0.0 {
            return base;
        }

        // Shift ratio toward whichever pool is performing better
        // Max adjustment: +/- 0.15 from base
        let explore_advantage = (avg_explore - avg_exploit) / (avg_explore + avg_exploit);
        let adjustment = explore_advantage * 0.15;

        (base + adjustment).clamp(0.1, 0.9)
    }

    /// Run the full allocation: classify ideas, optionally adjust ratio, then select.
    pub fn allocate(
        &self,
        ideas: Vec<Idea>,
        axes: &[ImprovementAxis],
        agent_contexts: &[AgentContext],
        recent_stats: &[GenerationStats],
    ) -> AllocationResult {
        // Filter out user-deleted ideas (priority <= -10)
        let ideas: Vec<Idea> = ideas
            .into_iter()
            .filter(|i| i.user_priority > -10)
            .collect();

        if ideas.is_empty() {
            return AllocationResult {
                selected: vec![],
                explore_count: 0,
                exploit_count: 0,
                effective_ratio: (self.config.explore_ratio, 1.0 - self.config.explore_ratio),
                ratio_adjusted: false,
            };
        }

        // Determine effective ratio
        let ratio_adjusted = self.config.adaptive && !recent_stats.is_empty();
        let explore_ratio = if ratio_adjusted {
            let window = &recent_stats
                [recent_stats.len().saturating_sub(self.config.adaptive_window)..];
            self.adaptive_ratio(window)
        } else {
            self.config.explore_ratio
        };

        // Classify all ideas
        let mut explore_ideas: Vec<AllocatedIdea> = Vec::new();
        let mut exploit_ideas: Vec<AllocatedIdea> = Vec::new();

        for idea in ideas {
            let agent_ctx = agent_contexts
                .iter()
                .find(|c| c.agent_id == idea.source_agent_id);

            let pool = self.classify(&idea, axes, agent_ctx);
            let priority_score = self.priority_score(&idea, &pool);

            let allocated = AllocatedIdea {
                idea,
                pool,
                priority_score,
            };

            match allocated.pool {
                Pool::Explore => explore_ideas.push(allocated),
                Pool::Exploit => exploit_ideas.push(allocated),
            }
        }

        // Sort by priority (highest first)
        explore_ideas.sort_by(|a, b| {
            b.priority_score
                .partial_cmp(&a.priority_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        exploit_ideas.sort_by(|a, b| {
            b.priority_score
                .partial_cmp(&a.priority_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        // Select according to ratio, respecting max_ideas.
        // If one pool has fewer ideas than its target, give the remaining
        // slots to the other pool so we always fill up to max_ideas.
        let max = self.config.max_ideas;
        let target_explore = ((max as f32) * explore_ratio).round() as usize;
        let target_exploit = max.saturating_sub(target_explore);

        let actual_explore = target_explore.min(explore_ideas.len());
        let actual_exploit = target_exploit.min(exploit_ideas.len());

        // Redistribute unused slots
        let remaining_explore_slots = target_explore - actual_explore;
        let remaining_exploit_slots = target_exploit - actual_exploit;

        let final_explore = actual_explore + remaining_exploit_slots.min(explore_ideas.len() - actual_explore);
        let final_exploit = actual_exploit + remaining_explore_slots.min(exploit_ideas.len() - actual_exploit);

        let selected_explore: Vec<AllocatedIdea> =
            explore_ideas.into_iter().take(final_explore).collect();
        let selected_exploit: Vec<AllocatedIdea> =
            exploit_ideas.into_iter().take(final_exploit).collect();

        let explore_count = selected_explore.len();
        let exploit_count = selected_exploit.len();

        let mut selected: Vec<AllocatedIdea> = Vec::with_capacity(explore_count + exploit_count);
        selected.extend(selected_explore);
        selected.extend(selected_exploit);

        let total = (explore_count + exploit_count) as f32;
        let effective_explore = if total > 0.0 {
            explore_count as f32 / total
        } else {
            explore_ratio
        };

        AllocationResult {
            selected,
            explore_count,
            exploit_count,
            effective_ratio: (effective_explore, 1.0 - effective_explore),
            ratio_adjusted,
        }
    }

    /// Compute a priority score for an idea within its pool.
    fn priority_score(&self, idea: &Idea, pool: &Pool) -> f32 {
        // Deleted ideas (priority <= -10) get score 0
        if idea.user_priority <= -10 {
            return 0.0;
        }

        let mut score: f32 = 0.5;

        match idea.complexity {
            Complexity::Large => {
                if *pool == Pool::Explore {
                    score += 0.2;
                }
            }
            Complexity::Small => {
                if *pool == Pool::Exploit {
                    score += 0.2; // Quick wins are high-priority exploits
                }
            }
            Complexity::Medium => {
                score += 0.1;
            }
        }

        // More affected files = more impactful
        if idea.files_likely_affected.len() > 5 {
            score += 0.1;
        }

        // Factor in user priority: each +1 adds 0.25, each -1 subtracts 0.25
        score += idea.user_priority as f32 * 0.25;

        score.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use evolver_core::types::{AgentId, IdeaId, IdeaStatus, IdeaType};

    fn make_idea(
        title: &str,
        complexity: Complexity,
        description: &str,
        agent_id: AgentId,
    ) -> Idea {
        Idea {
            id: IdeaId::new(),
            title: title.to_string(),
            description: description.to_string(),
            idea_type: IdeaType::Feature,
            complexity,
            rationale: "test".to_string(),
            files_likely_affected: vec!["src/main.rs".into()],
            status: IdeaStatus::Queued,
            pool: Pool::Exploit, // default, will be reclassified
            source_agent_id: agent_id,
            generation: 1,
            scores: None,
            created_at: Utc::now(),
            user_priority: 0,
            source: "agent".to_string(),
        }
    }

    fn make_axis(name: &str, relevance: f32) -> ImprovementAxis {
        ImprovementAxis {
            name: name.to_string(),
            description: format!("{name} axis"),
            relevance,
            current_state: "ok".to_string(),
            directions: vec![],
        }
    }

    #[test]
    fn test_classify_large_complexity_as_explore() {
        let controller = AllocationController::new(AllocationConfig::default());
        let agent_id = AgentId::new();
        let idea = make_idea("Big refactor", Complexity::Large, "refactor everything", agent_id);
        let ctx = AgentContext {
            agent_id,
            role: AgentRole::Discovery,
            success_rate: 0.5,
        };
        let pool = controller.classify(&idea, &[], Some(&ctx));
        // Large (0.4) + Discovery (0.2) = 0.6 >= 0.5
        assert_eq!(pool, Pool::Explore);
    }

    #[test]
    fn test_classify_small_exploit_idea() {
        let controller = AllocationController::new(AllocationConfig::default());
        let agent_id = AgentId::new();
        let idea = make_idea("Fix typo", Complexity::Small, "fix a typo in docs", agent_id);
        let ctx = AgentContext {
            agent_id,
            role: AgentRole::Implementation,
            success_rate: 0.9,
        };
        let pool = controller.classify(&idea, &[], Some(&ctx));
        // Small (0.0) + Implementation (0.0) = 0.0 < 0.5
        assert_eq!(pool, Pool::Exploit);
    }

    #[test]
    fn test_classify_novel_axis_boosts_explore() {
        let controller = AllocationController::new(AllocationConfig::default());
        let agent_id = AgentId::new();
        let idea = make_idea(
            "Add caching layer",
            Complexity::Medium,
            "implement caching for performance",
            agent_id,
        );
        let axes = vec![make_axis("caching", 0.9)];

        // Medium (0.1) + axis (0.3) = 0.4 < 0.5 → Exploit without agent context
        let pool = controller.classify(&idea, &axes, None);
        assert_eq!(pool, Pool::Exploit);

        // Add a Research agent: 0.1 + 0.3 + 0.2 = 0.6 → Explore
        let ctx = AgentContext {
            agent_id,
            role: AgentRole::Research,
            success_rate: 0.5,
        };
        let pool = controller.classify(&idea, &axes, Some(&ctx));
        assert_eq!(pool, Pool::Explore);
    }

    #[test]
    fn test_classify_low_success_agent_leans_explore() {
        let controller = AllocationController::new(AllocationConfig::default());
        let agent_id = AgentId::new();
        let idea = make_idea(
            "Experimental feature",
            Complexity::Large,
            "something new",
            agent_id,
        );
        let ctx = AgentContext {
            agent_id,
            role: AgentRole::Implementation,
            success_rate: 0.2,
        };
        // Large (0.4) + low success (0.1) = 0.5 → Explore
        let pool = controller.classify(&idea, &[], Some(&ctx));
        assert_eq!(pool, Pool::Explore);
    }

    #[test]
    fn test_classify_no_agent_context() {
        let controller = AllocationController::new(AllocationConfig::default());
        let agent_id = AgentId::new();

        // Large complexity alone: 0.4 < 0.5 → Exploit
        let idea = make_idea("Solo large", Complexity::Large, "big change", agent_id);
        let pool = controller.classify(&idea, &[], None);
        assert_eq!(pool, Pool::Exploit);

        // Large + novel axis: 0.4 + 0.3 = 0.7 → Explore
        let idea = make_idea("Solo large with axis", Complexity::Large, "performance work", agent_id);
        let axes = vec![make_axis("performance", 0.8)];
        let pool = controller.classify(&idea, &axes, None);
        assert_eq!(pool, Pool::Explore);
    }

    #[test]
    fn test_allocate_respects_ratio() {
        let config = AllocationConfig {
            explore_ratio: 0.3,
            max_ideas: 10,
            adaptive: false,
            ..Default::default()
        };
        let controller = AllocationController::new(config);

        let discovery_agent = AgentId::new();
        let impl_agent = AgentId::new();

        let mut ideas = Vec::new();
        for i in 0..5 {
            ideas.push(make_idea(
                &format!("Explore idea {i}"),
                Complexity::Large,
                "explore topic",
                discovery_agent,
            ));
        }
        for i in 0..5 {
            ideas.push(make_idea(
                &format!("Exploit idea {i}"),
                Complexity::Small,
                "quick fix",
                impl_agent,
            ));
        }

        let agent_contexts = vec![
            AgentContext {
                agent_id: discovery_agent,
                role: AgentRole::Discovery,
                success_rate: 0.5,
            },
            AgentContext {
                agent_id: impl_agent,
                role: AgentRole::Implementation,
                success_rate: 0.9,
            },
        ];

        let result = controller.allocate(ideas, &[], &agent_contexts, &[]);
        // 30% of 10 = 3 explore slots, 7 exploit slots.
        // Only 5 exploit ideas available → 2 unused exploit slots redistributed to explore.
        // Final: 5 explore (3 target + 2 redistributed), 5 exploit.
        assert_eq!(result.explore_count, 5);
        assert_eq!(result.exploit_count, 5);
        assert_eq!(result.selected.len(), 10);
        assert!(!result.ratio_adjusted);
    }

    #[test]
    fn test_allocate_empty_ideas() {
        let controller = AllocationController::new(AllocationConfig::default());
        let result = controller.allocate(vec![], &[], &[], &[]);
        assert!(result.selected.is_empty());
        assert_eq!(result.explore_count, 0);
        assert_eq!(result.exploit_count, 0);
    }

    #[test]
    fn test_adaptive_ratio_increases_explore_when_outperforming() {
        let config = AllocationConfig {
            explore_ratio: 0.3,
            adaptive: true,
            adaptive_window: 5,
            ..Default::default()
        };
        let controller = AllocationController::new(config);

        let stats = vec![
            GenerationStats {
                generation: 1,
                explore_count: 3,
                exploit_count: 7,
                explore_success_rate: 0.8,
                exploit_success_rate: 0.5,
                explore_avg_quality: 0.9,
                exploit_avg_quality: 0.4,
            },
            GenerationStats {
                generation: 2,
                explore_count: 3,
                exploit_count: 7,
                explore_success_rate: 0.7,
                exploit_success_rate: 0.4,
                explore_avg_quality: 0.85,
                exploit_avg_quality: 0.35,
            },
        ];

        let ratio = controller.adaptive_ratio(&stats);
        assert!(ratio > 0.3, "expected ratio > 0.3, got {ratio}");
        assert!(ratio <= 0.45, "expected ratio <= 0.45, got {ratio}");
    }

    #[test]
    fn test_adaptive_ratio_decreases_explore_when_underperforming() {
        let config = AllocationConfig {
            explore_ratio: 0.3,
            adaptive: true,
            adaptive_window: 5,
            ..Default::default()
        };
        let controller = AllocationController::new(config);

        let stats = vec![GenerationStats {
            generation: 1,
            explore_count: 3,
            exploit_count: 7,
            explore_success_rate: 0.2,
            exploit_success_rate: 0.8,
            explore_avg_quality: 0.2,
            exploit_avg_quality: 0.9,
        }];

        let ratio = controller.adaptive_ratio(&stats);
        assert!(ratio < 0.3, "expected ratio < 0.3, got {ratio}");
        assert!(ratio >= 0.1, "expected ratio >= 0.1, got {ratio}");
    }

    #[test]
    fn test_adaptive_ratio_empty_stats_returns_base() {
        let config = AllocationConfig {
            explore_ratio: 0.4,
            adaptive: true,
            ..Default::default()
        };
        let controller = AllocationController::new(config);
        let ratio = controller.adaptive_ratio(&[]);
        assert_eq!(ratio, 0.4);
    }

    #[test]
    fn test_adaptive_ratio_clamped() {
        let config = AllocationConfig {
            explore_ratio: 0.9,
            adaptive: true,
            ..Default::default()
        };
        let controller = AllocationController::new(config);

        let stats = vec![GenerationStats {
            generation: 1,
            explore_count: 9,
            exploit_count: 1,
            explore_success_rate: 1.0,
            exploit_success_rate: 0.0,
            explore_avg_quality: 1.0,
            exploit_avg_quality: 0.0,
        }];

        let ratio = controller.adaptive_ratio(&stats);
        assert!(ratio <= 0.9, "ratio clamped to max 0.9, got {ratio}");
        assert!(ratio >= 0.1, "ratio clamped to min 0.1, got {ratio}");
    }

    #[test]
    fn test_allocate_with_adaptive_mode() {
        let config = AllocationConfig {
            explore_ratio: 0.3,
            max_ideas: 10,
            adaptive: true,
            adaptive_window: 5,
        };
        let controller = AllocationController::new(config);

        let agent_id = AgentId::new();
        let discovery_agent = AgentId::new();

        let mut ideas = Vec::new();
        for i in 0..5 {
            ideas.push(make_idea(
                &format!("Explore idea {i}"),
                Complexity::Large,
                "explore",
                discovery_agent,
            ));
        }
        for i in 0..5 {
            ideas.push(make_idea(
                &format!("Exploit idea {i}"),
                Complexity::Small,
                "quick fix",
                agent_id,
            ));
        }

        let agent_contexts = vec![
            AgentContext {
                agent_id: discovery_agent,
                role: AgentRole::Discovery,
                success_rate: 0.5,
            },
            AgentContext {
                agent_id,
                role: AgentRole::Implementation,
                success_rate: 0.9,
            },
        ];

        // Explore outperforming
        let stats = vec![GenerationStats {
            generation: 1,
            explore_count: 3,
            exploit_count: 7,
            explore_success_rate: 0.9,
            exploit_success_rate: 0.3,
            explore_avg_quality: 0.9,
            exploit_avg_quality: 0.3,
        }];

        let result = controller.allocate(ideas, &[], &agent_contexts, &stats);
        assert!(result.ratio_adjusted);
        assert!(
            result.explore_count >= 3,
            "expected >= 3 explore, got {}",
            result.explore_count
        );
    }

    #[test]
    fn test_priority_score_ordering() {
        let config = AllocationConfig {
            explore_ratio: 1.0, // all explore to test ordering
            max_ideas: 3,
            adaptive: false,
            ..Default::default()
        };
        let controller = AllocationController::new(config);

        let agent_id = AgentId::new();

        let ideas = vec![
            make_idea("Small explore", Complexity::Small, "explore", agent_id),
            make_idea("Large explore", Complexity::Large, "explore", agent_id),
            make_idea("Medium explore", Complexity::Medium, "explore", agent_id),
        ];

        let agent_contexts = vec![AgentContext {
            agent_id,
            role: AgentRole::Discovery,
            success_rate: 0.2,
        }];

        let result = controller.allocate(ideas, &[], &agent_contexts, &[]);
        // Large should have highest priority within explore pool
        assert_eq!(result.selected[0].idea.title, "Large explore");
    }

    #[test]
    fn test_allocate_fewer_ideas_than_max() {
        let config = AllocationConfig {
            explore_ratio: 0.5,
            max_ideas: 20,
            adaptive: false,
            ..Default::default()
        };
        let controller = AllocationController::new(config);

        let agent_id = AgentId::new();
        let ideas = vec![
            make_idea("Idea 1", Complexity::Small, "fix", agent_id),
            make_idea("Idea 2", Complexity::Small, "fix", agent_id),
        ];

        let agent_contexts = vec![AgentContext {
            agent_id,
            role: AgentRole::Implementation,
            success_rate: 0.8,
        }];

        let result = controller.allocate(ideas, &[], &agent_contexts, &[]);
        // Only 2 ideas available, both classify as exploit
        assert_eq!(result.selected.len(), 2);
        assert_eq!(result.exploit_count, 2);
    }

    #[test]
    fn test_priority_score_includes_user_priority() {
        let controller = AllocationController::new(AllocationConfig::default());
        let agent_id = AgentId::new();
        let mut idea = make_idea("Test idea", Complexity::Medium, "test", agent_id);

        idea.user_priority = 2;
        let score_boosted = controller.priority_score(&idea, &Pool::Exploit);

        idea.user_priority = 0;
        let score_normal = controller.priority_score(&idea, &Pool::Exploit);

        assert!(
            score_boosted > score_normal,
            "boosted score ({}) should be greater than normal score ({})",
            score_boosted,
            score_normal
        );
    }

    #[test]
    fn test_priority_score_negative_user_priority() {
        let controller = AllocationController::new(AllocationConfig::default());
        let agent_id = AgentId::new();
        let mut idea = make_idea("Test idea", Complexity::Medium, "test", agent_id);

        idea.user_priority = -2;
        let score_demoted = controller.priority_score(&idea, &Pool::Exploit);

        idea.user_priority = 0;
        let score_normal = controller.priority_score(&idea, &Pool::Exploit);

        assert!(
            score_demoted < score_normal,
            "demoted score ({}) should be less than normal score ({})",
            score_demoted,
            score_normal
        );
    }

    #[test]
    fn test_deleted_ideas_get_zero_score() {
        let controller = AllocationController::new(AllocationConfig::default());
        let agent_id = AgentId::new();
        let mut idea = make_idea("Deleted idea", Complexity::Medium, "test", agent_id);
        idea.user_priority = -99;

        let score = controller.priority_score(&idea, &Pool::Exploit);
        assert_eq!(score, 0.0, "deleted ideas should have score 0.0");
    }

    #[test]
    fn test_deleted_ideas_filtered_from_allocation() {
        let config = AllocationConfig {
            max_ideas: 10,
            ..AllocationConfig::default()
        };
        let controller = AllocationController::new(config);
        let agent_id = AgentId::new();

        let mut idea1 = make_idea("Deleted idea", Complexity::Small, "fix", agent_id);
        idea1.user_priority = -99;

        let idea2 = make_idea("Normal idea", Complexity::Small, "fix", agent_id);

        let ideas = vec![idea1, idea2];
        let result = controller.allocate(ideas, &[], &[], &[]);

        // Only 1 idea should remain after filtering
        assert_eq!(result.selected.len(), 1);
        for selected in &result.selected {
            assert!(
                selected.idea.user_priority > -10,
                "deleted idea should not appear in allocation results"
            );
        }
    }
}
