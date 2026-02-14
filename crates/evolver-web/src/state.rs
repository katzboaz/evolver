use std::sync::Mutex;

/// Application state for the web UI.
///
/// WASM is single-threaded but we use Mutex for consistency with other
/// Rust patterns and potential future multi-threading scenarios.
#[allow(dead_code)]
pub struct WebAppState {
    /// URL of the evolver daemon server
    pub daemon_url: Mutex<String>,
    /// Cached status from last GET /status call
    pub status_cache: Mutex<Option<String>>,
    /// List of events received via WebSocket
    pub events: Mutex<Vec<String>>,
}

#[allow(dead_code)]
impl WebAppState {
    /// Create a new WebAppState with the given daemon URL.
    pub fn new(daemon_url: String) -> Self {
        Self {
            daemon_url: Mutex::new(daemon_url),
            status_cache: Mutex::new(None),
            events: Mutex::new(Vec::new()),
        }
    }

    /// Update the daemon URL.
    pub fn set_daemon_url(&self, url: String) {
        if let Ok(mut daemon_url) = self.daemon_url.lock() {
            *daemon_url = url;
        }
    }

    /// Get the current daemon URL.
    pub fn get_daemon_url(&self) -> String {
        self.daemon_url
            .lock()
            .map(|url| url.clone())
            .unwrap_or_else(|_| String::from("http://localhost:3000"))
    }

    /// Update the status cache with new status JSON.
    pub fn update_status(&self, status_json: String) {
        if let Ok(mut cache) = self.status_cache.lock() {
            *cache = Some(status_json);
        }
    }

    /// Get the cached status.
    pub fn get_status(&self) -> Option<String> {
        self.status_cache
            .lock()
            .ok()
            .and_then(|cache| cache.clone())
    }

    /// Add an event to the events list.
    pub fn add_event(&self, event_json: String) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event_json);
        }
    }

    /// Get all events.
    pub fn get_events(&self) -> Vec<String> {
        self.events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }

    /// Clear all events.
    pub fn clear_events(&self) {
        if let Ok(mut events) = self.events.lock() {
            events.clear();
        }
    }
}

impl Default for WebAppState {
    fn default() -> Self {
        Self::new(String::from("http://localhost:3000"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_state_has_default_values() {
        let state = WebAppState::new("http://example.com".to_string());
        assert_eq!(state.get_daemon_url(), "http://example.com");
        assert_eq!(state.get_status(), None);
        assert_eq!(state.get_events().len(), 0);
    }

    #[test]
    fn test_set_daemon_url() {
        let state = WebAppState::default();
        state.set_daemon_url("http://newurl.com".to_string());
        assert_eq!(state.get_daemon_url(), "http://newurl.com");
    }

    #[test]
    fn test_update_status() {
        let state = WebAppState::default();
        let status = r#"{"phase":"Running","generation":1}"#.to_string();
        state.update_status(status.clone());
        assert_eq!(state.get_status(), Some(status));
    }

    #[test]
    fn test_add_event() {
        let state = WebAppState::default();
        state.add_event("event1".to_string());
        state.add_event("event2".to_string());
        let events = state.get_events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], "event1");
        assert_eq!(events[1], "event2");
    }

    #[test]
    fn test_clear_events() {
        let state = WebAppState::default();
        state.add_event("event1".to_string());
        state.add_event("event2".to_string());
        state.clear_events();
        assert_eq!(state.get_events().len(), 0);
    }

    #[test]
    fn test_default_state() {
        let state = WebAppState::default();
        assert_eq!(state.get_daemon_url(), "http://localhost:3000");
        assert_eq!(state.get_status(), None);
        assert!(state.get_events().is_empty());
    }
}
