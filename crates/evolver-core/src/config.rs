use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ConfigError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Parse error: {0}")]
    Parse(#[from] toml::de::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolverConfig {
    #[serde(default)]
    pub general: GeneralConfig,
    #[serde(default)]
    pub budget: BudgetConfig,
    #[serde(default)]
    pub phases: PhaseConfig,
    #[serde(default)]
    pub validation: ValidationConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneralConfig {
    #[serde(default = "default_concurrency")]
    pub concurrency: u32,
    #[serde(default)]
    pub max_generations: u32,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_worker_timeout")]
    pub worker_timeout_minutes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BudgetConfig {
    #[serde(default = "default_max_cost")]
    pub max_cost_per_generation: f64,
    #[serde(default = "default_ratio")]
    pub explore_exploit_ratio: (u32, u32),
    #[serde(default = "default_true")]
    pub adaptive_ratio: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhaseConfig {
    #[serde(default = "default_discovery_freq")]
    pub discovery_frequency: u32,
    #[serde(default = "default_research_freq")]
    pub research_frequency: u32,
    #[serde(default = "default_true")]
    pub research_on_plateau: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationConfig {
    #[serde(default = "default_true")]
    pub require_integration_tests: bool,
    #[serde(default = "default_true")]
    pub require_chaos_tests: bool,
    #[serde(default = "default_true")]
    pub require_simulated_users: bool,
    #[serde(default = "default_chaos_timeout")]
    pub chaos_test_timeout: u32,
}

fn default_concurrency() -> u32 { 4 }
fn default_model() -> String { "claude-sonnet-4-5-20250929".to_string() }
fn default_worker_timeout() -> u32 { 30 }
fn default_max_cost() -> f64 { 5.0 }
fn default_ratio() -> (u32, u32) { (70, 30) }
fn default_true() -> bool { true }
fn default_discovery_freq() -> u32 { 3 }
fn default_research_freq() -> u32 { 5 }
fn default_chaos_timeout() -> u32 { 300 }

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            concurrency: default_concurrency(),
            max_generations: 0,
            model: default_model(),
            worker_timeout_minutes: default_worker_timeout(),
        }
    }
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            max_cost_per_generation: default_max_cost(),
            explore_exploit_ratio: default_ratio(),
            adaptive_ratio: true,
        }
    }
}

impl Default for PhaseConfig {
    fn default() -> Self {
        Self {
            discovery_frequency: default_discovery_freq(),
            research_frequency: default_research_freq(),
            research_on_plateau: true,
        }
    }
}

impl Default for ValidationConfig {
    fn default() -> Self {
        Self {
            require_integration_tests: true,
            require_chaos_tests: true,
            require_simulated_users: true,
            chaos_test_timeout: default_chaos_timeout(),
        }
    }
}

impl Default for EvolverConfig {
    fn default() -> Self {
        Self {
            general: GeneralConfig::default(),
            budget: BudgetConfig::default(),
            phases: PhaseConfig::default(),
            validation: ValidationConfig::default(),
        }
    }
}

impl EvolverConfig {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let content = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&content)?)
    }

    pub fn load_or_default(path: &Path) -> Self {
        Self::load(path).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        let content = toml::to_string_pretty(self)
            .map_err(|e| ConfigError::Io(std::io::Error::new(std::io::ErrorKind::Other, e)))?;
        std::fs::write(path, content)?;
        Ok(())
    }

    pub fn global_registry_path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".evolver")
            .join("registry.db")
    }

    pub fn project_db_path(project_root: &Path) -> PathBuf {
        project_root.join(".evolver").join("evolver.db")
    }

    pub fn project_config_path(project_root: &Path) -> PathBuf {
        project_root.join(".evolver").join("config.toml")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = EvolverConfig::default();
        assert_eq!(config.general.concurrency, 4);
        assert_eq!(config.budget.explore_exploit_ratio, (70, 30));
        assert!(config.validation.require_chaos_tests);
    }

    #[test]
    fn test_config_roundtrip() {
        let config = EvolverConfig::default();
        let toml_str = toml::to_string_pretty(&config).unwrap();
        let parsed: EvolverConfig = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed.general.concurrency, config.general.concurrency);
    }
}
