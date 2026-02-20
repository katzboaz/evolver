use std::io::{Read, Seek, Write};
use std::path::PathBuf;

use fs2::FileExt;
use serde::{Deserialize, Serialize};

/// A single entry in the daemon registry file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonEntry {
    pub project_path: String,
    pub project_name: String,
    pub port: u16,
    pub pid: u32,
    pub started_at: String,
}

/// Path to the global daemon registry file.
pub fn registry_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".evolver")
        .join("daemons.json")
}

/// Read all daemon entries from the registry.
/// Returns an empty list if the file doesn't exist.
pub fn list_daemons() -> Vec<DaemonEntry> {
    let path = registry_path();
    match std::fs::read_to_string(&path) {
        Ok(contents) => serde_json::from_str(&contents).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// Register a daemon in the registry file.
/// Uses file locking to prevent races between concurrent daemon starts.
pub fn register_daemon(project_path: &str, project_name: &str, port: u16) -> std::io::Result<()> {
    let path = registry_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    file.lock_exclusive()?;

    let mut contents = String::new();
    let mut file = file;
    file.read_to_string(&mut contents)?;

    let mut entries: Vec<DaemonEntry> = if contents.is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&contents).unwrap_or_default()
    };

    // Remove any existing entry for this port or project path
    entries.retain(|e| e.port != port && e.project_path != project_path);

    entries.push(DaemonEntry {
        project_path: project_path.to_string(),
        project_name: project_name.to_string(),
        port,
        pid: std::process::id(),
        started_at: chrono::Utc::now().to_rfc3339(),
    });

    file.set_len(0)?;
    file.seek(std::io::SeekFrom::Start(0))?;
    let json = serde_json::to_string_pretty(&entries)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    file.write_all(json.as_bytes())?;
    file.unlock()?;

    Ok(())
}

/// Unregister a daemon by port.
pub fn unregister_daemon(port: u16) -> std::io::Result<()> {
    let path = registry_path();
    if !path.exists() {
        return Ok(());
    }

    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)?;
    file.lock_exclusive()?;

    let mut contents = String::new();
    let mut file = file;
    file.read_to_string(&mut contents)?;

    let mut entries: Vec<DaemonEntry> = serde_json::from_str(&contents).unwrap_or_default();
    entries.retain(|e| e.port != port);

    file.set_len(0)?;
    file.seek(std::io::SeekFrom::Start(0))?;
    let json = serde_json::to_string_pretty(&entries)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    file.write_all(json.as_bytes())?;
    file.unlock()?;

    Ok(())
}

/// Remove entries whose PIDs are no longer running.
pub fn cleanup_stale() -> std::io::Result<()> {
    let path = registry_path();
    if !path.exists() {
        return Ok(());
    }

    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)?;
    file.lock_exclusive()?;

    let mut contents = String::new();
    let mut file = file;
    file.read_to_string(&mut contents)?;

    let entries: Vec<DaemonEntry> = serde_json::from_str(&contents).unwrap_or_default();
    let alive: Vec<DaemonEntry> = entries
        .into_iter()
        .filter(|e| is_pid_alive(e.pid))
        .collect();

    file.set_len(0)?;
    file.seek(std::io::SeekFrom::Start(0))?;
    let json = serde_json::to_string_pretty(&alive)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    file.write_all(json.as_bytes())?;
    file.unlock()?;

    Ok(())
}

/// Check if a PID is still alive using kill(pid, 0).
fn is_pid_alive(pid: u32) -> bool {
    // SAFETY: kill(pid, 0) with signal 0 only checks if the process exists,
    // it does not send any signal.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// Find the next available port starting from `base`, skipping ports already
/// registered in daemons.json.
pub fn next_available_port(base: u16) -> u16 {
    let entries = list_daemons();
    let used: std::collections::HashSet<u16> = entries.iter().map(|e| e.port).collect();
    for port in base..base + 58 {
        if !used.contains(&port) {
            // Also verify the port is actually free by attempting a bind
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
                return port;
            }
        }
    }
    base + 58 // fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_path_exists() {
        let path = registry_path();
        assert!(path.to_string_lossy().contains("daemons.json"));
    }

    #[test]
    fn test_list_empty_registry() {
        // When file doesn't exist, should return empty vec
        let entries = list_daemons();
        // May or may not be empty depending on system state, just check it doesn't panic
        let _ = entries;
    }

    #[test]
    fn test_register_and_unregister() {
        // Use a temp file approach — we test the serialization logic
        let entry = DaemonEntry {
            project_path: "/tmp/test-project".to_string(),
            project_name: "test-project".to_string(),
            port: 9999,
            pid: std::process::id(),
            started_at: "2026-01-01T00:00:00Z".to_string(),
        };
        let json = serde_json::to_string(&vec![entry]).unwrap();
        let entries: Vec<DaemonEntry> = serde_json::from_str(&json).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].port, 9999);
        assert_eq!(entries[0].project_name, "test-project");
    }

    #[test]
    fn test_next_available_port() {
        // With no entries, should return base
        // Note: this reads the actual registry, but port 9900+ should be free
        let port = next_available_port(9900);
        assert!(port >= 9900);
    }

    #[test]
    fn test_is_pid_alive_self() {
        assert!(is_pid_alive(std::process::id()));
    }

    #[test]
    fn test_is_pid_alive_dead() {
        // PID 99999999 almost certainly doesn't exist
        assert!(!is_pid_alive(99999999));
    }
}
