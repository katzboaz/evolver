use crate::api::Usage;

/// Budget limits for an agent loop run.
#[derive(Debug, Clone)]
pub struct BudgetConfig {
    pub max_turns: u32,
    pub max_input_tokens: u64,
    pub max_output_tokens: u64,
    pub max_cost_usd: f64,
}

impl BudgetConfig {
    pub fn unlimited() -> Self {
        Self {
            max_turns: 100,
            max_input_tokens: u64::MAX,
            max_output_tokens: u64::MAX,
            max_cost_usd: f64::MAX,
        }
    }
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            max_turns: 50,
            max_input_tokens: 1_000_000,
            max_output_tokens: 200_000,
            max_cost_usd: 10.0,
        }
    }
}

/// Per-million-token pricing for cost estimation.
struct ModelPricing {
    input_per_m: f64,
    output_per_m: f64,
}

/// Return approximate pricing for the given model name.
fn pricing_for_model(model: &str) -> ModelPricing {
    if model.contains("opus") {
        ModelPricing { input_per_m: 15.0, output_per_m: 75.0 }
    } else if model.contains("haiku") {
        ModelPricing { input_per_m: 0.80, output_per_m: 4.0 }
    } else {
        // Sonnet / unknown — use Sonnet pricing as default
        ModelPricing { input_per_m: 3.0, output_per_m: 15.0 }
    }
}

/// Tracks resource usage against a BudgetConfig.
#[derive(Debug)]
pub struct BudgetTracker {
    config: BudgetConfig,
    turns_used: u32,
    input_tokens_used: u64,
    output_tokens_used: u64,
    cost_usd: f64,
    input_price_per_m: f64,
    output_price_per_m: f64,
}

impl BudgetTracker {
    pub fn new(config: BudgetConfig) -> Self {
        // Default to Sonnet pricing; callers should use with_model for accuracy.
        Self {
            config,
            turns_used: 0,
            input_tokens_used: 0,
            output_tokens_used: 0,
            cost_usd: 0.0,
            input_price_per_m: 3.0,
            output_price_per_m: 15.0,
        }
    }

    /// Set pricing based on the model name.
    pub fn with_model(mut self, model: &str) -> Self {
        let p = pricing_for_model(model);
        self.input_price_per_m = p.input_per_m;
        self.output_price_per_m = p.output_per_m;
        self
    }

    pub fn record_turn(&mut self, usage: &Usage) {
        self.turns_used += 1;
        self.input_tokens_used += usage.input_tokens;
        self.output_tokens_used += usage.output_tokens;
        self.cost_usd += (usage.input_tokens as f64 * self.input_price_per_m / 1_000_000.0)
            + (usage.output_tokens as f64 * self.output_price_per_m / 1_000_000.0);
    }

    pub fn is_exceeded(&self) -> bool {
        self.turns_used >= self.config.max_turns
            || self.input_tokens_used >= self.config.max_input_tokens
            || self.output_tokens_used >= self.config.max_output_tokens
            || self.cost_usd >= self.config.max_cost_usd
    }

    pub fn turns_used(&self) -> u32 {
        self.turns_used
    }

    pub fn input_tokens_used(&self) -> u64 {
        self.input_tokens_used
    }

    pub fn output_tokens_used(&self) -> u64 {
        self.output_tokens_used
    }

    pub fn cost_usd(&self) -> f64 {
        self.cost_usd
    }

    pub fn remaining_turns(&self) -> u32 {
        self.config.max_turns.saturating_sub(self.turns_used)
    }

    pub fn exceeded_reason(&self) -> Option<String> {
        if self.turns_used >= self.config.max_turns {
            Some(format!("max turns exceeded ({}/{})", self.turns_used, self.config.max_turns))
        } else if self.input_tokens_used >= self.config.max_input_tokens {
            Some(format!("max input tokens exceeded ({}/{})", self.input_tokens_used, self.config.max_input_tokens))
        } else if self.output_tokens_used >= self.config.max_output_tokens {
            Some(format!("max output tokens exceeded ({}/{})", self.output_tokens_used, self.config.max_output_tokens))
        } else if self.cost_usd >= self.config.max_cost_usd {
            Some(format!("max cost exceeded (${:.4}/${:.4})", self.cost_usd, self.config.max_cost_usd))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_budget_config_unlimited() {
        let config = BudgetConfig::unlimited();
        assert_eq!(config.max_turns, 100);
        assert_eq!(config.max_input_tokens, u64::MAX);
    }

    #[test]
    fn test_budget_config_default() {
        let config = BudgetConfig::default();
        assert_eq!(config.max_turns, 50);
        assert_eq!(config.max_input_tokens, 1_000_000);
    }

    #[test]
    fn test_budget_tracker_not_exceeded_initially() {
        let tracker = BudgetTracker::new(BudgetConfig::default());
        assert!(!tracker.is_exceeded());
        assert_eq!(tracker.turns_used(), 0);
    }

    #[test]
    fn test_budget_tracker_records_usage() {
        let mut tracker = BudgetTracker::new(BudgetConfig::default());
        tracker.record_turn(&Usage { input_tokens: 100, output_tokens: 50 });
        assert_eq!(tracker.turns_used(), 1);
        assert_eq!(tracker.input_tokens_used(), 100);
        assert_eq!(tracker.output_tokens_used(), 50);
        assert!(tracker.cost_usd() > 0.0);
    }

    #[test]
    fn test_budget_tracker_max_turns_exceeded() {
        let config = BudgetConfig { max_turns: 2, ..BudgetConfig::default() };
        let mut tracker = BudgetTracker::new(config);
        tracker.record_turn(&Usage { input_tokens: 10, output_tokens: 5 });
        assert!(!tracker.is_exceeded());
        tracker.record_turn(&Usage { input_tokens: 10, output_tokens: 5 });
        assert!(tracker.is_exceeded());
        assert!(tracker.exceeded_reason().unwrap().contains("max turns"));
    }

    #[test]
    fn test_budget_tracker_max_input_tokens_exceeded() {
        let config = BudgetConfig {
            max_input_tokens: 100,
            ..BudgetConfig::default()
        };
        let mut tracker = BudgetTracker::new(config);
        tracker.record_turn(&Usage { input_tokens: 101, output_tokens: 5 });
        assert!(tracker.is_exceeded());
        assert!(tracker.exceeded_reason().unwrap().contains("input tokens"));
    }

    #[test]
    fn test_budget_tracker_max_output_tokens_exceeded() {
        let config = BudgetConfig {
            max_output_tokens: 50,
            ..BudgetConfig::default()
        };
        let mut tracker = BudgetTracker::new(config);
        tracker.record_turn(&Usage { input_tokens: 10, output_tokens: 51 });
        assert!(tracker.is_exceeded());
        assert!(tracker.exceeded_reason().unwrap().contains("output tokens"));
    }

    #[test]
    fn test_budget_tracker_remaining_turns() {
        let config = BudgetConfig { max_turns: 5, ..BudgetConfig::default() };
        let mut tracker = BudgetTracker::new(config);
        assert_eq!(tracker.remaining_turns(), 5);
        tracker.record_turn(&Usage { input_tokens: 10, output_tokens: 5 });
        assert_eq!(tracker.remaining_turns(), 4);
    }

    #[test]
    fn test_budget_not_exceeded_returns_none() {
        let tracker = BudgetTracker::new(BudgetConfig::unlimited());
        assert!(tracker.exceeded_reason().is_none());
    }
}
