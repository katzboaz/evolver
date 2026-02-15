use evolver_core::daemon_registry::{self, DaemonEntry};

use crate::client::DaemonClient;

/// An active connection to a specific project's daemon.
pub struct ProjectConnection {
    pub client: DaemonClient,
    pub project_name: String,
    pub project_path: String,
    pub port: u16,
}

/// Manages discovery and switching between multiple project daemons.
pub struct ProjectManager {
    entries: Vec<DaemonEntry>,
    current_index: usize,
}

impl ProjectManager {
    /// Create a new ProjectManager by reading the daemon registry.
    /// Cleans up stale entries (dead PIDs) on load.
    pub fn load() -> Self {
        let _ = daemon_registry::cleanup_stale();
        let entries = daemon_registry::list_daemons();
        Self {
            entries,
            current_index: 0,
        }
    }

    /// Reload entries from the registry (e.g., after a daemon starts/stops).
    pub fn reload(&mut self) {
        let _ = daemon_registry::cleanup_stale();
        self.entries = daemon_registry::list_daemons();
        if self.current_index >= self.entries.len() {
            self.current_index = 0;
        }
    }

    /// Number of registered projects.
    pub fn count(&self) -> usize {
        self.entries.len()
    }

    /// Current project index (1-based for display).
    pub fn current_display_index(&self) -> usize {
        self.current_index + 1
    }

    /// Connect to the project at the current index.
    /// Returns None if no projects are registered.
    pub async fn connect_current(&self) -> Option<ProjectConnection> {
        let entry = self.entries.get(self.current_index)?;
        let url = format!("http://127.0.0.1:{}", entry.port);
        let client = DaemonClient::new(&url);

        // Try to get project info from daemon, fall back to registry data
        let (name, path) = match client.get_info().await {
            Ok(info) => (
                info.get("project_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&entry.project_name)
                    .to_string(),
                info.get("project_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&entry.project_path)
                    .to_string(),
            ),
            Err(_) => (entry.project_name.clone(), entry.project_path.clone()),
        };

        Some(ProjectConnection {
            client,
            project_name: name,
            project_path: path,
            port: entry.port,
        })
    }

    /// Switch to the next project. Returns true if the index changed.
    pub fn next(&mut self) -> bool {
        if self.entries.len() <= 1 {
            return false;
        }
        self.current_index = (self.current_index + 1) % self.entries.len();
        true
    }

    /// Switch to the previous project. Returns true if the index changed.
    pub fn prev(&mut self) -> bool {
        if self.entries.len() <= 1 {
            return false;
        }
        if self.current_index == 0 {
            self.current_index = self.entries.len() - 1;
        } else {
            self.current_index -= 1;
        }
        true
    }

    /// Find a project by port and set it as current. Returns true if found.
    pub fn select_by_port(&mut self, port: u16) -> bool {
        if let Some(idx) = self.entries.iter().position(|e| e.port == port) {
            self.current_index = idx;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entries(n: usize) -> Vec<DaemonEntry> {
        (0..n)
            .map(|i| DaemonEntry {
                project_path: format!("/tmp/project-{}", i),
                project_name: format!("project-{}", i),
                port: 3742 + i as u16,
                pid: std::process::id(),
                started_at: "2026-01-01T00:00:00Z".to_string(),
            })
            .collect()
    }

    #[test]
    fn test_next_wraps_around() {
        let mut pm = ProjectManager {
            entries: make_entries(3),
            current_index: 0,
        };
        assert!(pm.next());
        assert_eq!(pm.current_index, 1);
        assert!(pm.next());
        assert_eq!(pm.current_index, 2);
        assert!(pm.next());
        assert_eq!(pm.current_index, 0); // wrapped
    }

    #[test]
    fn test_prev_wraps_around() {
        let mut pm = ProjectManager {
            entries: make_entries(3),
            current_index: 0,
        };
        assert!(pm.prev());
        assert_eq!(pm.current_index, 2); // wrapped to end
    }

    #[test]
    fn test_single_project_no_switch() {
        let mut pm = ProjectManager {
            entries: make_entries(1),
            current_index: 0,
        };
        assert!(!pm.next());
        assert!(!pm.prev());
        assert_eq!(pm.current_index, 0);
    }

    #[test]
    fn test_no_projects() {
        let mut pm = ProjectManager {
            entries: Vec::new(),
            current_index: 0,
        };
        assert!(!pm.next());
        assert_eq!(pm.count(), 0);
    }

    #[test]
    fn test_select_by_port() {
        let mut pm = ProjectManager {
            entries: make_entries(3),
            current_index: 0,
        };
        assert!(pm.select_by_port(3744));
        assert_eq!(pm.current_index, 2);
        assert!(!pm.select_by_port(9999)); // not found
    }

    #[test]
    fn test_display_index_is_one_based() {
        let pm = ProjectManager {
            entries: make_entries(3),
            current_index: 0,
        };
        assert_eq!(pm.current_display_index(), 1);
    }
}
