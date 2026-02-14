use std::path::PathBuf;

use super::{resolve_sandboxed_path, Tool, ToolError};

pub struct FileEditTool {
    sandbox_root: PathBuf,
}

impl FileEditTool {
    pub fn new(sandbox_root: PathBuf) -> Self {
        Self { sandbox_root }
    }
}

#[async_trait::async_trait]
impl Tool for FileEditTool {
    fn name(&self) -> &str {
        "file_edit"
    }

    fn description(&self) -> &str {
        "Find and replace text in a file within the sandbox"
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Relative path to the file within the sandbox"
                },
                "old_string": {
                    "type": "string",
                    "description": "The exact text to find"
                },
                "new_string": {
                    "type": "string",
                    "description": "The text to replace it with"
                }
            },
            "required": ["path", "old_string", "new_string"]
        })
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let path_str = input["path"]
            .as_str()
            .ok_or_else(|| ToolError::InvalidInput("missing 'path' field".into()))?;
        let old_string = input["old_string"]
            .as_str()
            .ok_or_else(|| ToolError::InvalidInput("missing 'old_string' field".into()))?;
        let new_string = input["new_string"]
            .as_str()
            .ok_or_else(|| ToolError::InvalidInput("missing 'new_string' field".into()))?;

        let resolved = resolve_sandboxed_path(&self.sandbox_root, path_str)?;

        if !resolved.exists() {
            return Err(ToolError::FileNotFound(path_str.to_string()));
        }

        let content = std::fs::read_to_string(&resolved)?;

        if !content.contains(old_string) {
            return Err(ToolError::InvalidInput(format!(
                "old_string not found in {}",
                path_str
            )));
        }

        let new_content = content.replacen(old_string, new_string, 1);
        std::fs::write(&resolved, &new_content)?;

        Ok(format!("edited {}", path_str))
    }
}
