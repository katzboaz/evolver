pub mod bash;
pub mod file_edit;
pub mod file_read;
pub mod file_write;
pub mod glob_tool;
pub mod grep_tool;

use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("path escapes sandbox: {0}")]
    PathEscape(String),
    #[error("file not found: {0}")]
    FileNotFound(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("command timed out after {0}s")]
    Timeout(u64),
    #[error("command failed: {0}")]
    CommandFailed(String),
}

/// A tool definition that can be sent to the Anthropic API.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

#[async_trait::async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn input_schema(&self) -> serde_json::Value;
    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError>;

    fn to_definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name().to_string(),
            description: self.description().to_string(),
            input_schema: self.input_schema(),
        }
    }
}

/// Resolve a relative path within a sandbox root, ensuring the result stays inside.
/// Returns the canonicalized absolute path on success.
fn resolve_sandboxed_path(sandbox_root: &Path, relative: &str) -> Result<PathBuf, ToolError> {
    // Quick lexical check before any filesystem operations
    let canonical_root = sandbox_root
        .canonicalize()
        .map_err(|e| ToolError::Io(e))?;

    let joined = sandbox_root.join(relative);

    // For paths that don't exist yet (writes), we canonicalize the parent
    let resolved = if joined.exists() {
        match joined.canonicalize() {
            Ok(p) => p,
            Err(_) => return Err(ToolError::PathEscape(relative.to_string())),
        }
    } else {
        let parent = joined
            .parent()
            .ok_or_else(|| ToolError::InvalidInput("path has no parent".into()))?;
        if !parent.exists() {
            // Before creating dirs, check if the parent would escape
            // Walk up to find an existing ancestor and verify it's inside the sandbox
            let mut ancestor = parent.to_path_buf();
            while !ancestor.exists() {
                match ancestor.parent() {
                    Some(p) => ancestor = p.to_path_buf(),
                    None => return Err(ToolError::PathEscape(relative.to_string())),
                }
            }
            match ancestor.canonicalize() {
                Ok(canonical_ancestor) if canonical_ancestor.starts_with(&canonical_root) => {
                    std::fs::create_dir_all(parent)?;
                }
                _ => return Err(ToolError::PathEscape(relative.to_string())),
            }
        }
        match parent.canonicalize() {
            Ok(canonical_parent) => {
                let filename = joined
                    .file_name()
                    .ok_or_else(|| ToolError::InvalidInput("path has no filename".into()))?;
                canonical_parent.join(filename)
            }
            Err(_) => return Err(ToolError::PathEscape(relative.to_string())),
        }
    };

    if !resolved.starts_with(&canonical_root) {
        return Err(ToolError::PathEscape(relative.to_string()));
    }
    Ok(resolved)
}

pub use bash::BashTool;
pub use file_edit::FileEditTool;
pub use file_read::FileReadTool;
pub use file_write::FileWriteTool;
pub use glob_tool::GlobTool;
pub use grep_tool::GrepTool;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_file_read_within_sandbox() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("test.txt");
        fs::write(&file_path, "hello world").unwrap();

        let tool = FileReadTool::new(dir.path().to_path_buf());
        let input = serde_json::json!({"path": "test.txt"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("hello world"));
    }

    #[tokio::test]
    async fn test_file_read_blocks_path_escape() {
        let dir = TempDir::new().unwrap();
        let tool = FileReadTool::new(dir.path().to_path_buf());
        let input = serde_json::json!({"path": "../../../etc/passwd"});
        let result = tool.execute(input).await;
        assert!(result.is_err());
        match result.unwrap_err() {
            ToolError::PathEscape(_) => {}
            other => panic!("expected PathEscape, got: {other}"),
        }
    }

    #[tokio::test]
    async fn test_file_write_and_read_back() {
        let dir = TempDir::new().unwrap();
        let write_tool = FileWriteTool::new(dir.path().to_path_buf());
        let read_tool = FileReadTool::new(dir.path().to_path_buf());

        let write_input = serde_json::json!({"path": "output.txt", "content": "written content"});
        write_tool.execute(write_input).await.unwrap();

        let read_input = serde_json::json!({"path": "output.txt"});
        let result = read_tool.execute(read_input).await.unwrap();
        assert!(result.contains("written content"));
    }

    #[tokio::test]
    async fn test_file_edit_find_replace() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join("edit_me.txt");
        fs::write(&file_path, "hello world, hello rust").unwrap();

        let tool = FileEditTool::new(dir.path().to_path_buf());
        let input = serde_json::json!({
            "path": "edit_me.txt",
            "old_string": "hello world",
            "new_string": "goodbye world"
        });
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("edited"));

        let contents = fs::read_to_string(&file_path).unwrap();
        assert_eq!(contents, "goodbye world, hello rust");
    }

    #[tokio::test]
    async fn test_bash_executes_in_sandbox() {
        let dir = TempDir::new().unwrap();
        let tool = BashTool::new(dir.path().to_path_buf());
        let input = serde_json::json!({"command": "pwd"});
        let result = tool.execute(input).await.unwrap();
        // canonicalize for macOS /private/var vs /var
        let canonical = dir.path().canonicalize().unwrap();
        assert!(result.contains(canonical.to_str().unwrap()));
    }

    #[tokio::test]
    async fn test_glob_tool() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("foo.rs"), "").unwrap();
        fs::write(dir.path().join("bar.rs"), "").unwrap();
        fs::write(dir.path().join("baz.txt"), "").unwrap();

        let tool = GlobTool::new(dir.path().to_path_buf());
        let input = serde_json::json!({"pattern": "*.rs"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("foo.rs"));
        assert!(result.contains("bar.rs"));
        assert!(!result.contains("baz.txt"));
    }

    #[tokio::test]
    async fn test_grep_tool() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("a.txt"), "hello world\nfoo bar").unwrap();
        fs::write(dir.path().join("b.txt"), "no match here").unwrap();
        fs::write(dir.path().join("c.txt"), "another hello line").unwrap();

        let tool = GrepTool::new(dir.path().to_path_buf());
        let input = serde_json::json!({"pattern": "hello"});
        let result = tool.execute(input).await.unwrap();
        assert!(result.contains("a.txt"));
        assert!(result.contains("c.txt"));
        assert!(!result.contains("b.txt"));
    }
}
