use anyhow::Result;
use serde::Deserialize;

/// HTTP client for communicating with the evolver daemon API.
pub struct DaemonClient {
    base_url: String,
    client: reqwest::Client,
}

/// Response from the daemon's `/status` endpoint.
#[derive(Debug, Deserialize)]
pub struct StatusResponse {
    pub phase: String,
    pub generation: u32,
    pub active_workers: usize,
    pub is_running: bool,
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
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            client: reqwest::Client::new(),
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
}
