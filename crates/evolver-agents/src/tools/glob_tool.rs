use std::path::PathBuf;

use super::{Tool, ToolError};

pub struct GlobTool {
    sandbox_root: PathBuf,
}

impl GlobTool {
    pub fn new(sandbox_root: PathBuf) -> Self {
        Self { sandbox_root }
    }
}

#[async_trait::async_trait]
impl Tool for GlobTool {
    fn name(&self) -> &str {
        "glob"
    }

    fn description(&self) -> &str {
        "Find files matching a glob pattern within the sandbox"
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Glob pattern to match files (e.g. '*.rs', '**/*.txt')"
                }
            },
            "required": ["pattern"]
        })
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let pattern = input["pattern"]
            .as_str()
            .ok_or_else(|| ToolError::InvalidInput("missing 'pattern' field".into()))?;

        let full_pattern = self.sandbox_root.join(pattern);
        let full_pattern_str = full_pattern.to_str().ok_or_else(|| {
            ToolError::InvalidInput("pattern contains invalid UTF-8".into())
        })?;

        let canonical_root = self.sandbox_root.canonicalize()?;

        let entries = glob::glob(full_pattern_str)
            .map_err(|e| ToolError::InvalidInput(format!("invalid glob pattern: {}", e)))?;

        let mut matches = Vec::new();
        for entry in entries {
            let path = entry.map_err(|e| ToolError::Io(e.into_error()))?;
            // Verify path stays within sandbox
            if let Ok(canonical) = path.canonicalize() {
                if canonical.starts_with(&canonical_root) {
                    // Return relative path
                    if let Ok(rel) = canonical.strip_prefix(&canonical_root) {
                        matches.push(rel.display().to_string());
                    }
                }
            }
        }

        matches.sort();
        Ok(matches.join("\n"))
    }
}
