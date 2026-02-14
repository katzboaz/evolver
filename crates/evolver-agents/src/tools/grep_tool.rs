use std::path::PathBuf;

use super::{Tool, ToolError};

pub struct GrepTool {
    sandbox_root: PathBuf,
}

impl GrepTool {
    pub fn new(sandbox_root: PathBuf) -> Self {
        Self { sandbox_root }
    }
}

#[async_trait::async_trait]
impl Tool for GrepTool {
    fn name(&self) -> &str {
        "grep"
    }

    fn description(&self) -> &str {
        "Search file contents using a regex pattern within the sandbox"
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regex pattern to search for"
                },
                "glob": {
                    "type": "string",
                    "description": "Optional glob to filter which files to search (default: '**/*')"
                }
            },
            "required": ["pattern"]
        })
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let pattern_str = input["pattern"]
            .as_str()
            .ok_or_else(|| ToolError::InvalidInput("missing 'pattern' field".into()))?;

        let file_glob = input["glob"].as_str().unwrap_or("**/*");

        let regex = regex::Regex::new(pattern_str)
            .map_err(|e| ToolError::InvalidInput(format!("invalid regex: {}", e)))?;

        let full_glob = self.sandbox_root.join(file_glob);
        let full_glob_str = full_glob.to_str().ok_or_else(|| {
            ToolError::InvalidInput("glob contains invalid UTF-8".into())
        })?;

        let canonical_root = self.sandbox_root.canonicalize()?;

        let entries = glob::glob(full_glob_str)
            .map_err(|e| ToolError::InvalidInput(format!("invalid glob pattern: {}", e)))?;

        let mut results = Vec::new();
        for entry in entries {
            let path = entry.map_err(|e| ToolError::Io(e.into_error()))?;
            if !path.is_file() {
                continue;
            }
            // Verify path stays within sandbox
            let canonical = match path.canonicalize() {
                Ok(c) if c.starts_with(&canonical_root) => c,
                _ => continue,
            };

            let rel = canonical
                .strip_prefix(&canonical_root)
                .unwrap_or(&canonical);

            let content = match std::fs::read_to_string(&canonical) {
                Ok(c) => c,
                Err(_) => continue, // skip binary/unreadable files
            };

            for (line_num, line) in content.lines().enumerate() {
                if regex.is_match(line) {
                    results.push(format!(
                        "{}:{}: {}",
                        rel.display(),
                        line_num + 1,
                        line
                    ));
                }
            }
        }

        if results.is_empty() {
            Ok("no matches found".to_string())
        } else {
            Ok(results.join("\n"))
        }
    }
}
