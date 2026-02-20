use std::path::PathBuf;
use std::time::Duration;

use super::{Tool, ToolError};

const MAX_OUTPUT_BYTES: usize = 512 * 1024;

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

fn truncate_output(bytes: &[u8]) -> String {
    if bytes.len() > MAX_OUTPUT_BYTES {
        let mut s = String::from_utf8_lossy(&bytes[..MAX_OUTPUT_BYTES]).into_owned();
        s.push_str("\n[output truncated]");
        s
    } else {
        String::from_utf8_lossy(bytes).into_owned()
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

        // Issue 3: Cap agent-controlled timeout to the configured max.
        let timeout = input["timeout"]
            .as_u64()
            .map(|secs| Duration::from_secs(secs.min(self.timeout.as_secs())))
            .unwrap_or(self.timeout);

        // Issue 1: Clear all env vars and allow only safe, non-secret variables.
        let safe_vars: &[&str] = &[
            "HOME", "PATH", "USER", "LANG", "TERM", "CARGO_HOME", "RUSTUP_HOME",
        ];
        let mut cmd = tokio::process::Command::new("bash");
        cmd.arg("-c")
            .arg(command)
            .current_dir(&self.sandbox_root)
            .env_clear()
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        for var in safe_vars {
            if let Ok(val) = std::env::var(var) {
                cmd.env(var, val);
            }
        }

        let mut child = cmd.spawn()?;

        // Use a helper future that we can cancel without losing the child handle.
        // We read stdout/stderr via `take()` so that on timeout we still own `child`
        // and can kill it.
        let mut stdout_pipe = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();

        let collect_future = async {
            let mut stdout_buf = Vec::new();
            let mut stderr_buf = Vec::new();
            if let Some(ref mut pipe) = stdout_pipe {
                tokio::io::AsyncReadExt::read_to_end(pipe, &mut stdout_buf).await?;
            }
            if let Some(ref mut pipe) = stderr_pipe {
                tokio::io::AsyncReadExt::read_to_end(pipe, &mut stderr_buf).await?;
            }
            let status = child.wait().await?;
            Ok::<_, std::io::Error>(std::process::Output { status, stdout: stdout_buf, stderr: stderr_buf })
        };

        let output = match tokio::time::timeout(timeout, collect_future).await {
            Ok(result) => result.map_err(ToolError::Io)?,
            Err(_) => {
                // Kill the child process to avoid leaving orphans.
                let _ = child.kill().await;
                return Err(ToolError::Timeout(timeout.as_secs()));
            }
        };

        // Issue 7: Truncate stdout/stderr beyond MAX_OUTPUT_BYTES.
        let stdout = truncate_output(&output.stdout);
        let stderr = truncate_output(&output.stderr);

        if output.status.success() {
            let mut result = stdout;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::path::PathBuf;

    fn sandbox() -> PathBuf {
        env::temp_dir()
    }

    // Issue 1: ANTHROPIC_API_KEY must not be present in the child env.
    #[tokio::test]
    async fn test_env_sanitized() {
        // Set a sensitive variable in the current process.
        env::set_var("ANTHROPIC_API_KEY", "sk-test-secret");

        let tool = BashTool::new(sandbox());
        let input = serde_json::json!({ "command": "echo ${ANTHROPIC_API_KEY:-NOT_SET}" });
        let result = tool.execute(input).await.expect("command should succeed");

        // The variable should not leak into the child process.
        assert!(
            result.trim() == "NOT_SET",
            "ANTHROPIC_API_KEY leaked into child env: {}",
            result
        );
    }

    // Issue 3: Agent-supplied timeout must not exceed the configured max.
    #[tokio::test]
    async fn test_timeout_capped() {
        // Configure tool with a 2-second max timeout.
        let tool = BashTool::new(sandbox()).with_timeout(Duration::from_secs(2));

        // Request a 9999-second timeout — should be capped to 2 seconds.
        // The command sleeps for 5 seconds, so if capping works it will time out.
        let input = serde_json::json!({ "command": "sleep 5", "timeout": 9999 });
        let result = tool.execute(input).await;

        assert!(
            matches!(result, Err(ToolError::Timeout(_))),
            "expected Timeout error but got: {:?}",
            result
        );
    }

    // Issue 7: Output beyond MAX_OUTPUT_BYTES must be truncated.
    #[tokio::test]
    async fn test_output_truncated() {
        // Generate output larger than MAX_OUTPUT_BYTES (512 KiB).
        // `yes` produces infinite 'y\n', so pipe and limit with head.
        let byte_count = MAX_OUTPUT_BYTES + 1024;
        let tool = BashTool::new(sandbox());
        let input = serde_json::json!({
            "command": format!("yes | head -c {}", byte_count)
        });
        let result = tool.execute(input).await.expect("command should succeed");

        assert!(
            result.ends_with("[output truncated]"),
            "expected truncation marker but got output of {} bytes",
            result.len()
        );
        // Result string length should be at most MAX_OUTPUT_BYTES + marker overhead.
        assert!(result.len() < byte_count);
    }
}
