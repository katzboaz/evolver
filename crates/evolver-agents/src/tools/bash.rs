use std::path::PathBuf;
use std::time::Duration;

use super::{Tool, ToolError};

pub struct BashTool {
    sandbox_root: PathBuf,
    timeout: Duration,
}

impl BashTool {
    pub fn new(sandbox_root: PathBuf) -> Self {
        Self {
            sandbox_root,
            timeout: Duration::from_secs(120),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

#[async_trait::async_trait]
impl Tool for BashTool {
    fn name(&self) -> &str {
        "bash"
    }

    fn description(&self) -> &str {
        "Execute a bash command within the sandbox directory"
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The bash command to execute"
                },
                "timeout": {
                    "type": "integer",
                    "description": "Optional timeout in seconds"
                }
            },
            "required": ["command"]
        })
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String, ToolError> {
        let command = input["command"]
            .as_str()
            .ok_or_else(|| ToolError::InvalidInput("missing 'command' field".into()))?;

        let timeout = input["timeout"]
            .as_u64()
            .map(Duration::from_secs)
            .unwrap_or(self.timeout);

        let child = tokio::process::Command::new("bash")
            .arg("-c")
            .arg(command)
            .current_dir(&self.sandbox_root)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;

        let output = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| ToolError::Timeout(timeout.as_secs()))?
            .map_err(|e| ToolError::Io(e))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        if output.status.success() {
            let mut result = stdout.to_string();
            if !stderr.is_empty() {
                result.push_str(&format!("\nstderr: {}", stderr));
            }
            Ok(result)
        } else {
            let code = output.status.code().unwrap_or(-1);
            Err(ToolError::CommandFailed(format!(
                "exit code {}\nstdout: {}\nstderr: {}",
                code, stdout, stderr
            )))
        }
    }
}
