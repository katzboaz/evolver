use crate::types::Phase;
use serde::{Deserialize, Serialize};
use chrono::{DateTime, Utc};

/// Runtime state of the daemon (in-memory, synced to clients via WebSocket)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonState {
    pub phase: Phase,
    pub current_generation: u32,
    pub active_workers: Vec<ActiveWorker>,
    pub started_at: Option<DateTime<Utc>>,
    pub is_paused: bool,
    pub total_cost_usd: f64,
    pub total_ideas_merged: u32,
    pub total_ideas_failed: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveWorker {
    pub idea_id: String,
    pub title: String,
    pub progress: f32, // 0.0-1.0 estimated
    pub pool: String,
    pub started_at: DateTime<Utc>,
}

impl Default for DaemonState {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            current_generation: 0,
            active_workers: Vec::new(),
            started_at: None,
            is_paused: false,
            total_cost_usd: 0.0,
            total_ideas_merged: 0,
            total_ideas_failed: 0,
        }
    }
}
