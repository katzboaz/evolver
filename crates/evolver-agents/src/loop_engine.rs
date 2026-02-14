use crate::api::{
    ContentBlock, Message, MessagesRequest, MessagesResponse, Usage,
    ToolDefinition as ApiToolDefinition,
};
use crate::budget::{BudgetConfig, BudgetTracker};
use crate::tools::{Tool, ToolError};
use evolver_core::types::TokenUsage;
use thiserror::Error;

// --- Errors ---

#[derive(Debug, Error)]
pub enum LoopError {
    #[error("API error: {0}")]
    Api(#[from] crate::api::ApiError),
    #[error("Budget exceeded: {0}")]
    BudgetExceeded(String),
    #[error("No tools available for tool call: {0}")]
    ToolNotFound(String),
    #[error("Tool execution error: {0}")]
    ToolExecution(#[from] ToolError),
}

// --- ApiClient trait ---

/// Trait abstracting the Anthropic API client for testability.
#[async_trait::async_trait]
pub trait ApiClient: Send + Sync {
    async fn send_messages(&self, request: &MessagesRequest) -> crate::api::Result<MessagesResponse>;
}

#[async_trait::async_trait]
impl ApiClient for crate::api::AnthropicClient {
    async fn send_messages(&self, request: &MessagesRequest) -> crate::api::Result<MessagesResponse> {
        self.send_messages(request).await
    }
}

/// Blanket impl so `&C` can be used where `C: ApiClient` is expected.
/// This allows sharing a single client across multiple `AgentLoopEngine` instances.
#[async_trait::async_trait]
impl<C: ApiClient> ApiClient for &C {
    async fn send_messages(&self, request: &MessagesRequest) -> crate::api::Result<MessagesResponse> {
        (**self).send_messages(request).await
    }
}

// --- Agent Events ---

#[derive(Debug, Clone)]
pub enum AgentEvent {
    TurnStart { turn: u32 },
    TokenDelta(String),
    ToolCallStart { name: String, input: serde_json::Value },
    ToolCallResult { name: String, output: String, is_error: bool },
    TurnComplete { turn: u32, usage: Usage },
    BudgetWarning { reason: String },
    Finished(AgentLoopResult),
}

// --- Result ---

#[derive(Debug, Clone)]
pub struct AgentLoopResult {
    pub final_text: String,
    pub turns: u32,
    pub token_usage: TokenUsage,
    pub terminated_early: bool,
    pub termination_reason: Option<String>,
    pub tool_calls: Vec<ToolCallRecord>,
}

#[derive(Debug, Clone)]
pub struct ToolCallRecord {
    pub turn: u32,
    pub tool_name: String,
    pub input: serde_json::Value,
    pub output: String,
    pub is_error: bool,
}

// --- Engine ---

pub struct AgentLoopEngine<C: ApiClient> {
    client: C,
    tools: Vec<Box<dyn Tool>>,
    budget: BudgetConfig,
    model: String,
    event_tx: Option<tokio::sync::mpsc::Sender<AgentEvent>>,
}

impl<C: ApiClient> AgentLoopEngine<C> {
    pub fn new(client: C, tools: Vec<Box<dyn Tool>>, budget: BudgetConfig) -> Self {
        Self {
            client,
            tools,
            budget,
            model: "claude-sonnet-4-5-20250929".to_string(),
            event_tx: None,
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    pub fn with_event_channel(mut self, tx: tokio::sync::mpsc::Sender<AgentEvent>) -> Self {
        self.event_tx = Some(tx);
        self
    }

    async fn emit(&self, event: AgentEvent) {
        if let Some(tx) = &self.event_tx {
            let _ = tx.send(event).await;
        }
    }

    pub async fn run(
        &self,
        user_message: &str,
        system_prompt: Option<&str>,
    ) -> Result<AgentLoopResult, LoopError> {
        let mut tracker = BudgetTracker::new(self.budget.clone()).with_model(&self.model);
        let mut messages: Vec<Message> = vec![Message {
            role: "user".to_string(),
            content: vec![ContentBlock::Text {
                text: user_message.to_string(),
            }],
        }];
        let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
        let mut total_usage = TokenUsage::default();

        // Build tool definitions from registered tools
        let tool_defs: Vec<ApiToolDefinition> = self
            .tools
            .iter()
            .map(|t| ApiToolDefinition {
                name: t.name().to_string(),
                description: t.description().to_string(),
                input_schema: t.input_schema(),
            })
            .collect();

        loop {
            let turn = tracker.turns_used() + 1;
            self.emit(AgentEvent::TurnStart { turn }).await;

            // Build request
            let mut request = MessagesRequest::new(&self.model).max_tokens(4096);
            if let Some(sys) = system_prompt {
                request = request.system(sys);
            }
            request.messages = messages.clone();
            for td in &tool_defs {
                request.tools.push(td.clone());
            }

            // Send to API
            let response = self.client.send_messages(&request).await?;

            // Track usage
            let usage = &response.usage;
            tracker.record_turn(usage);
            total_usage = total_usage + TokenUsage {
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cost_usd: 0.0,
            };
            // Use BudgetTracker's cost calculation for accuracy
            total_usage.cost_usd = tracker.cost_usd();

            self.emit(AgentEvent::TurnComplete {
                turn,
                usage: usage.clone(),
            })
            .await;

            let stop_reason = response.stop_reason.as_deref().unwrap_or("end_turn");

            match stop_reason {
                "end_turn" => {
                    let final_text = response.text();
                    let result = AgentLoopResult {
                        final_text,
                        turns: tracker.turns_used(),
                        token_usage: total_usage,
                        terminated_early: false,
                        termination_reason: None,
                        tool_calls,
                    };
                    self.emit(AgentEvent::Finished(result.clone())).await;
                    return Ok(result);
                }
                "tool_use" => {
                    // Append assistant response to messages
                    messages.push(Message {
                        role: "assistant".to_string(),
                        content: response.content.clone(),
                    });

                    // Execute each tool call
                    let tool_use_blocks = response.tool_use_blocks();
                    let mut tool_result_blocks: Vec<ContentBlock> = Vec::new();

                    for tu in &tool_use_blocks {
                        self.emit(AgentEvent::ToolCallStart {
                            name: tu.name.clone(),
                            input: tu.input.clone(),
                        })
                        .await;

                        let tool = self.tools.iter().find(|t| t.name() == tu.name);

                        let (output, is_error) = match tool {
                            Some(t) => match t.execute(tu.input.clone()).await {
                                Ok(output) => (output, false),
                                Err(e) => (format!("Tool error: {e}"), true),
                            },
                            None => (format!("Unknown tool: {}", tu.name), true),
                        };

                        self.emit(AgentEvent::ToolCallResult {
                            name: tu.name.clone(),
                            output: output.clone(),
                            is_error,
                        })
                        .await;

                        tool_calls.push(ToolCallRecord {
                            turn: tracker.turns_used(),
                            tool_name: tu.name.clone(),
                            input: tu.input.clone(),
                            output: output.clone(),
                            is_error,
                        });

                        tool_result_blocks.push(ContentBlock::ToolResult {
                            tool_use_id: tu.id.clone(),
                            content: output,
                        });
                    }

                    // Append tool results as a user message
                    messages.push(Message {
                        role: "user".to_string(),
                        content: tool_result_blocks,
                    });
                }
                other => {
                    // Unknown stop reason, treat as end_turn
                    let final_text = response.text();
                    let result = AgentLoopResult {
                        final_text,
                        turns: tracker.turns_used(),
                        token_usage: total_usage,
                        terminated_early: false,
                        termination_reason: Some(format!("unknown stop_reason: {other}")),
                        tool_calls,
                    };
                    self.emit(AgentEvent::Finished(result.clone())).await;
                    return Ok(result);
                }
            }

            // Check budget after processing the turn
            if tracker.is_exceeded() {
                let reason = tracker
                    .exceeded_reason()
                    .unwrap_or_else(|| "budget exceeded".to_string());
                self.emit(AgentEvent::BudgetWarning {
                    reason: reason.clone(),
                })
                .await;

                let result = AgentLoopResult {
                    final_text: response.text(),
                    turns: tracker.turns_used(),
                    token_usage: total_usage,
                    terminated_early: true,
                    termination_reason: Some(reason),
                    tool_calls,
                };
                self.emit(AgentEvent::Finished(result.clone())).await;
                return Ok(result);
            }
        }
    }
}

// --- Mock types for testing ---

#[cfg(test)]
pub mod testing {
    use super::*;

    /// A mock API client that returns pre-configured responses in order.
    #[derive(Clone)]
    pub struct MockApiClient {
        responses: std::sync::Arc<std::sync::Mutex<Vec<MessagesResponse>>>,
        repeating: Option<MessagesResponse>,
    }

    impl MockApiClient {
        pub fn new(responses: Vec<MessagesResponse>) -> Self {
            // Reverse so we can pop from the back (FIFO)
            let mut reversed = responses;
            reversed.reverse();
            Self {
                responses: std::sync::Arc::new(std::sync::Mutex::new(reversed)),
                repeating: None,
            }
        }

        pub fn new_repeating(response: MessagesResponse) -> Self {
            Self {
                responses: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
                repeating: Some(response),
            }
        }
    }

    #[async_trait::async_trait]
    impl ApiClient for MockApiClient {
        async fn send_messages(
            &self,
            _request: &MessagesRequest,
        ) -> crate::api::Result<MessagesResponse> {
            let mut responses = self.responses.lock().unwrap();
            if let Some(resp) = responses.pop() {
                Ok(resp)
            } else if let Some(ref repeating) = self.repeating {
                Ok(repeating.clone())
            } else {
                panic!("MockApiClient: no more responses configured");
            }
        }
    }

    pub fn mock_text_response(text: &str) -> MessagesResponse {
        MessagesResponse {
            id: "msg_mock".to_string(),
            content: vec![ContentBlock::Text {
                text: text.to_string(),
            }],
            stop_reason: Some("end_turn".to_string()),
            usage: Usage {
                input_tokens: 100,
                output_tokens: 50,
            },
        }
    }

    pub fn mock_tool_use_response(
        tool_name: &str,
        input: serde_json::Value,
    ) -> MessagesResponse {
        MessagesResponse {
            id: "msg_mock".to_string(),
            content: vec![
                ContentBlock::Text {
                    text: format!("I'll use {tool_name}."),
                },
                ContentBlock::ToolUse {
                    id: format!("tu_{tool_name}"),
                    name: tool_name.to_string(),
                    input,
                },
            ],
            stop_reason: Some("tool_use".to_string()),
            usage: Usage {
                input_tokens: 100,
                output_tokens: 50,
            },
        }
    }

    /// A simple mock tool that returns a fixed output.
    pub struct MockTool {
        name: String,
        output: String,
    }

    impl MockTool {
        pub fn new(name: &str, output: &str) -> Self {
            Self {
                name: name.to_string(),
                output: output.to_string(),
            }
        }
    }

    #[async_trait::async_trait]
    impl Tool for MockTool {
        fn name(&self) -> &str {
            &self.name
        }

        fn description(&self) -> &str {
            "A mock tool for testing"
        }

        fn input_schema(&self) -> serde_json::Value {
            serde_json::json!({
                "type": "object",
                "properties": {}
            })
        }

        async fn execute(
            &self,
            _input: serde_json::Value,
        ) -> Result<String, ToolError> {
            Ok(self.output.clone())
        }
    }

    /// A mock tool that always fails.
    pub struct FailingMockTool {
        name: String,
    }

    impl FailingMockTool {
        pub fn new(name: &str) -> Self {
            Self {
                name: name.to_string(),
            }
        }
    }

    #[async_trait::async_trait]
    impl Tool for FailingMockTool {
        fn name(&self) -> &str {
            &self.name
        }

        fn description(&self) -> &str {
            "A mock tool that always fails"
        }

        fn input_schema(&self) -> serde_json::Value {
            serde_json::json!({
                "type": "object",
                "properties": {}
            })
        }

        async fn execute(
            &self,
            _input: serde_json::Value,
        ) -> Result<String, ToolError> {
            Err(ToolError::CommandFailed("mock failure".to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::testing::*;

    #[tokio::test]
    async fn test_loop_terminates_on_end_turn() {
        let mock_client = MockApiClient::new(vec![mock_text_response(
            "Here is my analysis.",
        )]);
        let engine =
            AgentLoopEngine::new(mock_client, vec![], BudgetConfig::unlimited());
        let result = engine.run("Analyze this", None).await.unwrap();
        assert_eq!(result.final_text, "Here is my analysis.");
        assert_eq!(result.turns, 1);
        assert!(!result.terminated_early);
        assert!(result.tool_calls.is_empty());
    }

    #[tokio::test]
    async fn test_loop_with_system_prompt() {
        let mock_client = MockApiClient::new(vec![mock_text_response("Done.")]);
        let engine =
            AgentLoopEngine::new(mock_client, vec![], BudgetConfig::unlimited());
        let result = engine
            .run("Do something", Some("You are a helpful assistant."))
            .await
            .unwrap();
        assert_eq!(result.final_text, "Done.");
        assert_eq!(result.turns, 1);
    }

    #[tokio::test]
    async fn test_loop_executes_tool_and_continues() {
        let mock_client = MockApiClient::new(vec![
            mock_tool_use_response("file_read", serde_json::json!({"path": "test.txt"})),
            mock_text_response("The file contains hello."),
        ]);
        let tools: Vec<Box<dyn Tool>> =
            vec![Box::new(MockTool::new("file_read", "hello world"))];
        let engine = AgentLoopEngine::new(mock_client, tools, BudgetConfig::unlimited());
        let result = engine.run("Read test.txt", None).await.unwrap();
        assert_eq!(result.final_text, "The file contains hello.");
        assert_eq!(result.turns, 2);
        assert!(!result.terminated_early);
        assert_eq!(result.tool_calls.len(), 1);
        assert_eq!(result.tool_calls[0].tool_name, "file_read");
        assert_eq!(result.tool_calls[0].output, "hello world");
        assert!(!result.tool_calls[0].is_error);
    }

    #[tokio::test]
    async fn test_loop_multiple_tool_calls_in_one_turn() {
        // Response with two tool_use blocks in one turn
        let response = MessagesResponse {
            id: "msg_multi".to_string(),
            content: vec![
                ContentBlock::ToolUse {
                    id: "tu_1".to_string(),
                    name: "file_read".to_string(),
                    input: serde_json::json!({"path": "a.rs"}),
                },
                ContentBlock::ToolUse {
                    id: "tu_2".to_string(),
                    name: "file_read".to_string(),
                    input: serde_json::json!({"path": "b.rs"}),
                },
            ],
            stop_reason: Some("tool_use".to_string()),
            usage: Usage {
                input_tokens: 100,
                output_tokens: 50,
            },
        };
        let mock_client = MockApiClient::new(vec![
            response,
            mock_text_response("Both files read."),
        ]);
        let tools: Vec<Box<dyn Tool>> =
            vec![Box::new(MockTool::new("file_read", "contents"))];
        let engine = AgentLoopEngine::new(mock_client, tools, BudgetConfig::unlimited());
        let result = engine.run("Read both files", None).await.unwrap();
        assert_eq!(result.turns, 2);
        assert_eq!(result.tool_calls.len(), 2);
    }

    #[tokio::test]
    async fn test_loop_respects_max_turns() {
        let mock_client = MockApiClient::new_repeating(mock_tool_use_response(
            "file_read",
            serde_json::json!({"path": "test.txt"}),
        ));
        let tools: Vec<Box<dyn Tool>> =
            vec![Box::new(MockTool::new("file_read", "data"))];
        let budget = BudgetConfig {
            max_turns: 3,
            ..BudgetConfig::default()
        };
        let engine = AgentLoopEngine::new(mock_client, tools, budget);
        let result = engine.run("Read everything", None).await.unwrap();
        assert!(result.turns <= 3);
        assert!(result.terminated_early);
        assert!(result
            .termination_reason
            .as_ref()
            .unwrap()
            .contains("max turns"));
    }

    #[tokio::test]
    async fn test_loop_respects_token_budget() {
        // Each turn uses 100 input + 50 output tokens
        let mock_client = MockApiClient::new_repeating(mock_tool_use_response(
            "file_read",
            serde_json::json!({"path": "test.txt"}),
        ));
        let tools: Vec<Box<dyn Tool>> =
            vec![Box::new(MockTool::new("file_read", "data"))];
        let budget = BudgetConfig {
            max_turns: 100,
            max_input_tokens: 250, // Will exceed after 3 turns (300 > 250)
            ..BudgetConfig::default()
        };
        let engine = AgentLoopEngine::new(mock_client, tools, budget);
        let result = engine.run("Read everything", None).await.unwrap();
        assert!(result.terminated_early);
        assert!(result
            .termination_reason
            .as_ref()
            .unwrap()
            .contains("input tokens"));
    }

    #[tokio::test]
    async fn test_loop_handles_unknown_tool() {
        let mock_client = MockApiClient::new(vec![
            mock_tool_use_response("nonexistent_tool", serde_json::json!({})),
            mock_text_response("OK, that tool didn't work."),
        ]);
        // No tools registered
        let engine =
            AgentLoopEngine::new(mock_client, vec![], BudgetConfig::unlimited());
        let result = engine.run("Try a tool", None).await.unwrap();
        assert_eq!(result.turns, 2);
        assert_eq!(result.tool_calls.len(), 1);
        assert!(result.tool_calls[0].is_error);
        assert!(result.tool_calls[0].output.contains("Unknown tool"));
    }

    #[tokio::test]
    async fn test_loop_handles_tool_execution_error() {
        let mock_client = MockApiClient::new(vec![
            mock_tool_use_response("failing_tool", serde_json::json!({})),
            mock_text_response("The tool failed, but I'll continue."),
        ]);
        let tools: Vec<Box<dyn Tool>> =
            vec![Box::new(FailingMockTool::new("failing_tool"))];
        let engine = AgentLoopEngine::new(mock_client, tools, BudgetConfig::unlimited());
        let result = engine.run("Use the tool", None).await.unwrap();
        assert_eq!(result.turns, 2);
        assert_eq!(result.tool_calls.len(), 1);
        assert!(result.tool_calls[0].is_error);
        assert!(result.tool_calls[0].output.contains("Tool error"));
    }

    #[tokio::test]
    async fn test_loop_with_event_channel() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(32);
        let mock_client = MockApiClient::new(vec![mock_text_response("Hello!")]);
        let engine =
            AgentLoopEngine::new(mock_client, vec![], BudgetConfig::unlimited())
                .with_event_channel(tx);
        let result = engine.run("Hi", None).await.unwrap();
        assert_eq!(result.final_text, "Hello!");

        // Drain events
        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        // Should have TurnStart, TurnComplete, and Finished events
        assert!(events.iter().any(|e| matches!(e, AgentEvent::TurnStart { turn: 1 })));
        assert!(events.iter().any(|e| matches!(e, AgentEvent::Finished(_))));
    }

    #[tokio::test]
    async fn test_loop_tool_chain() {
        // Tool A -> Tool B -> end_turn, testing multi-step tool usage
        let mock_client = MockApiClient::new(vec![
            mock_tool_use_response("tool_a", serde_json::json!({"x": 1})),
            mock_tool_use_response("tool_b", serde_json::json!({"y": 2})),
            mock_text_response("All done with both tools."),
        ]);
        let tools: Vec<Box<dyn Tool>> = vec![
            Box::new(MockTool::new("tool_a", "result_a")),
            Box::new(MockTool::new("tool_b", "result_b")),
        ];
        let engine = AgentLoopEngine::new(mock_client, tools, BudgetConfig::unlimited());
        let result = engine.run("Use both tools", None).await.unwrap();
        assert_eq!(result.turns, 3);
        assert_eq!(result.tool_calls.len(), 2);
        assert_eq!(result.tool_calls[0].tool_name, "tool_a");
        assert_eq!(result.tool_calls[1].tool_name, "tool_b");
        assert_eq!(result.final_text, "All done with both tools.");
    }

    #[tokio::test]
    async fn test_loop_immediate_end_turn_no_tools() {
        let mock_client = MockApiClient::new(vec![mock_text_response("Simple response.")]);
        let engine =
            AgentLoopEngine::new(mock_client, vec![], BudgetConfig::unlimited());
        let result = engine.run("Hello", None).await.unwrap();
        assert_eq!(result.turns, 1);
        assert_eq!(result.final_text, "Simple response.");
        assert!(!result.terminated_early);
        assert!(result.termination_reason.is_none());
        assert!(result.tool_calls.is_empty());
        assert_eq!(result.token_usage.input_tokens, 100);
        assert_eq!(result.token_usage.output_tokens, 50);
    }
}
