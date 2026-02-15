use std::time::Duration;

use anyhow::Result;
use serde::Deserialize;

/// HTTP client for communicating with the evolver daemon API.
#[derive(Clone)]
pub struct DaemonClient {
    base_url: String,
    client: reqwest::Client,
}

/// Info about a single active worker, matching the daemon's `ActiveWorkerResponse`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ActiveWorkerInfo {
    pub idea_id: String,
    pub title: String,
    pub progress: f32,
    pub pool: String,
    pub started_at: String,
}

/// Response from the daemon's `/status` endpoint.
#[derive(Debug, Default, Deserialize)]
pub struct StatusResponse {
    pub phase: String,
    pub generation: u32,
    pub active_workers: Vec<ActiveWorkerInfo>,
    pub is_running: bool,
    #[serde(default)]
    pub is_paused: bool,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub total_ideas_merged: u32,
    #[serde(default)]
    pub total_ideas_failed: u32,
    #[serde(default)]
    pub total_cost_usd: f64,
}

impl StatusResponse {
    /// Convenience: number of active workers.
    pub fn worker_count(&self) -> usize {
        self.active_workers.len()
    }
}

/// Response from command endpoints (`/run`, `/stop`, `/pause`, `/resume`).
#[derive(Debug, Deserialize)]
struct CommandResponse {
    #[allow(dead_code)]
    ok: bool,
    #[allow(dead_code)]
    message: String,
}

impl DaemonClient {
    /// Create a new client pointing at the given daemon base URL.
    ///
    /// The `base_url` should be something like `http://127.0.0.1:3000`.
    pub fn new(base_url: &str) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .connect_timeout(Duration::from_secs(1))
            .build()
            .unwrap_or_default();
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            client,
        }
    }

    /// Return the base URL this client is configured with.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Fetch the current daemon status.
    pub async fn get_status(&self) -> Result<StatusResponse> {
        let url = format!("{}/status", self.base_url);
        let resp = self.client.get(&url).send().await?.json::<StatusResponse>().await?;
        Ok(resp)
    }

    /// Send a "run" command to the daemon.
    pub async fn send_run(&self) -> Result<()> {
        let url = format!("{}/run", self.base_url);
        self.client.post(&url).send().await?.json::<CommandResponse>().await?;
        Ok(())
    }

    /// Send a "stop" command to the daemon.
    pub async fn send_stop(&self) -> Result<()> {
        let url = format!("{}/stop", self.base_url);
        self.client.post(&url).send().await?.json::<CommandResponse>().await?;
        Ok(())
    }

    /// Send a "pause" command to the daemon.
    pub async fn send_pause(&self) -> Result<()> {
        let url = format!("{}/pause", self.base_url);
        self.client.post(&url).send().await?.json::<CommandResponse>().await?;
        Ok(())
    }

    /// Send a "resume" command to the daemon.
    pub async fn send_resume(&self) -> Result<()> {
        let url = format!("{}/resume", self.base_url);
        self.client.post(&url).send().await?.json::<CommandResponse>().await?;
        Ok(())
    }

    /// List all ideas from the daemon.
    pub async fn list_ideas(&self) -> Result<Vec<serde_json::Value>> {
        let url = format!("{}/ideas", self.base_url);
        let resp = self
            .client
            .get(&url)
            .send()
            .await?
            .json::<Vec<serde_json::Value>>()
            .await?;
        Ok(resp)
    }

    /// List all registered agents from the daemon.
    pub async fn list_agents(&self) -> Result<Vec<serde_json::Value>> {
        let url = format!("{}/registry/agents", self.base_url);
        let resp = self
            .client
            .get(&url)
            .send()
            .await?
            .json::<Vec<serde_json::Value>>()
            .await?;
        Ok(resp)
    }

    /// List failure records from the daemon.
    pub async fn get_failures(&self) -> Result<Vec<serde_json::Value>> {
        let url = format!("{}/failures", self.base_url);
        let resp = self
            .client
            .get(&url)
            .send()
            .await?
            .json::<Vec<serde_json::Value>>()
            .await?;
        Ok(resp)
    }

    /// Fetch generation history from the daemon.
    ///
    /// The `format` parameter controls output format (e.g. "md", "json").
    pub async fn get_history(&self, format: &str) -> Result<String> {
        let url = format!("{}/history?format={}", self.base_url, format);
        let resp = self.client.get(&url).send().await?.text().await?;
        Ok(resp)
    }

    /// Set an idea's user priority (-2 to +2, or -99 to delete).
    pub async fn set_idea_priority(&self, id: &str, priority: i32) -> Result<()> {
        let url = format!("{}/ideas/{}/priority", self.base_url, id);
        self.client
            .post(&url)
            .json(&serde_json::json!({"priority": priority}))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Add a user-submitted idea.
    pub async fn add_idea(&self, title: &str, description: &str) -> Result<serde_json::Value> {
        let url = format!("{}/ideas", self.base_url);
        let resp = self
            .client
            .post(&url)
            .json(&serde_json::json!({"title": title, "description": description}))
            .send()
            .await?
            .json::<serde_json::Value>()
            .await?;
        Ok(resp)
    }

    /// Retry a failed idea (re-queues it).
    pub async fn retry_idea(&self, id: &str) -> Result<()> {
        let url = format!("{}/ideas/{}/retry", self.base_url, id);
        self.client.post(&url).send().await?.error_for_status()?;
        Ok(())
    }

    /// Get steering axes and their weights.
    pub async fn get_steering(&self) -> Result<Vec<serde_json::Value>> {
        let url = format!("{}/steering", self.base_url);
        let resp = self
            .client
            .get(&url)
            .send()
            .await?
            .json::<Vec<serde_json::Value>>()
            .await?;
        Ok(resp)
    }

    /// Fetch project info from the daemon.
    pub async fn get_info(&self) -> Result<serde_json::Value> {
        let url = format!("{}/info", self.base_url);
        let resp = self.client.get(&url).send().await?.json::<serde_json::Value>().await?;
        Ok(resp)
    }

    /// Set weight for a steering axis.
    pub async fn set_axis_weight(&self, axis: &str, weight: u32) -> Result<()> {
        let url = format!("{}/steering", self.base_url);
        self.client
            .put(&url)
            .json(&serde_json::json!({"axis": axis, "weight": weight}))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Get current merge mode.
    pub async fn get_merge_mode(&self) -> Result<String> {
        let url = format!("{}/merge-mode", self.base_url);
        let resp = self
            .client
            .get(&url)
            .send()
            .await?
            .json::<serde_json::Value>()
            .await?;
        Ok(resp["mode"].as_str().unwrap_or("Auto").to_string())
    }

    /// Set merge mode ("auto" or "manual").
    pub async fn set_merge_mode(&self, mode: &str) -> Result<()> {
        let url = format!("{}/merge-mode", self.base_url);
        self.client
            .put(&url)
            .json(&serde_json::json!({"mode": mode}))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Approve a merge-pending idea.
    pub async fn approve_merge(&self, id: &str) -> Result<()> {
        let url = format!("{}/merge-queue/{}/approve", self.base_url, id);
        self.client.post(&url).send().await?.error_for_status()?;
        Ok(())
    }

    /// Reject a merge-pending idea.
    pub async fn reject_merge(&self, id: &str) -> Result<()> {
        let url = format!("{}/merge-queue/{}/reject", self.base_url, id);
        self.client.post(&url).send().await?.error_for_status()?;
        Ok(())
    }
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_daemon_client_construction() {
        let client = DaemonClient::new("http://127.0.0.1:3000");
        assert_eq!(client.base_url(), "http://127.0.0.1:3000");
    }

    #[test]
    fn test_daemon_client_strips_trailing_slash() {
        let client = DaemonClient::new("http://127.0.0.1:3000/");
        assert_eq!(client.base_url(), "http://127.0.0.1:3000");
    }

    #[test]
    fn test_daemon_client_custom_url() {
        let client = DaemonClient::new("http://my-daemon:8080/api");
        assert_eq!(client.base_url(), "http://my-daemon:8080/api");
    }

    #[test]
    fn test_daemon_client_methods_exist() {
        // Verify that all public async methods compile and the client can be created.
        let client = DaemonClient::new("http://127.0.0.1:3742");
        assert_eq!(client.base_url(), "http://127.0.0.1:3742");
        // The async methods (get_status, send_run, send_stop, send_pause,
        // send_resume, list_ideas, list_agents, get_history) are verified
        // at compile time by their existence.
    }
}
