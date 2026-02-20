use futures::Stream;
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use std::pin::Pin;
use thiserror::Error;

// --- Errors ---

#[derive(Debug, Error)]
pub enum ApiError {
    #[error("HTTP request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("API error {status}: {message}")]
    ApiResponse { status: u16, message: String },
    #[error("Stream error: {0}")]
    Stream(String),
    #[error("Invalid API key: contains characters not allowed in HTTP headers")]
    InvalidApiKey,
}

pub type Result<T> = std::result::Result<T, ApiError>;

// --- API Types ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text { text: String },
    ToolUse { id: String, name: String, input: serde_json::Value },
    ToolResult { tool_use_id: String, content: String },
}

/// A helper struct for extracting tool_use blocks from a response.
#[derive(Debug, Clone)]
pub struct ToolUseBlock {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: Vec<ContentBlock>,
}

// --- Request ---

#[derive(Debug, Clone, Serialize)]
pub struct MessagesRequest {
    pub model: String,
    pub max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    pub messages: Vec<Message>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolDefinition>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stream: bool,
}

impl MessagesRequest {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            max_tokens: 4096,
            system: None,
            messages: Vec::new(),
            tools: Vec::new(),
            stream: false,
        }
    }

    pub fn system(mut self, system: impl Into<String>) -> Self {
        self.system = Some(system.into());
        self
    }

    pub fn max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = max_tokens;
        self
    }

    pub fn user(mut self, text: impl Into<String>) -> Self {
        self.messages.push(Message {
            role: "user".to_string(),
            content: vec![ContentBlock::Text { text: text.into() }],
        });
        self
    }

    pub fn assistant(mut self, text: impl Into<String>) -> Self {
        self.messages.push(Message {
            role: "assistant".to_string(),
            content: vec![ContentBlock::Text { text: text.into() }],
        });
        self
    }

    pub fn add_tool(mut self, tool: ToolDefinition) -> Self {
        self.tools.push(tool);
        self
    }

    pub fn tool_result(mut self, tool_use_id: impl Into<String>, content: impl Into<String>) -> Self {
        self.messages.push(Message {
            role: "user".to_string(),
            content: vec![ContentBlock::ToolResult {
                tool_use_id: tool_use_id.into(),
                content: content.into(),
            }],
        });
        self
    }
}

// --- Response ---

#[derive(Debug, Clone, Deserialize)]
pub struct MessagesResponse {
    pub id: String,
    pub content: Vec<ContentBlock>,
    pub stop_reason: Option<String>,
    pub usage: Usage,
}

impl MessagesResponse {
    pub fn has_text(&self) -> bool {
        self.content.iter().any(|b| matches!(b, ContentBlock::Text { .. }))
    }

    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }

    pub fn has_tool_use(&self) -> bool {
        self.content.iter().any(|b| matches!(b, ContentBlock::ToolUse { .. }))
    }

    pub fn tool_use_blocks(&self) -> Vec<ToolUseBlock> {
        self.content
            .iter()
            .filter_map(|b| match b {
                ContentBlock::ToolUse { id, name, input } => Some(ToolUseBlock {
                    id: id.clone(),
                    name: name.clone(),
                    input: input.clone(),
                }),
                _ => None,
            })
            .collect()
    }
}

// --- Streaming ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Delta {
    TextDelta { text: String },
    InputJsonDelta { partial_json: String },
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    MessageStart { message: MessagesResponse },
    ContentBlockStart { index: usize, content_block: ContentBlock },
    ContentBlockDelta { index: usize, delta: Delta },
    ContentBlockStop { index: usize },
    MessageDelta { stop_reason: Option<String>, usage: Usage },
    MessageStop,
    Ping,
}

// Internal structs for deserializing SSE event data
#[derive(Debug, Deserialize)]
struct SseMessageStart {
    message: MessagesResponse,
}

#[derive(Debug, Deserialize)]
struct SseContentBlockStart {
    index: usize,
    content_block: ContentBlock,
}

#[derive(Debug, Deserialize)]
struct SseContentBlockDelta {
    index: usize,
    delta: Delta,
}

#[derive(Debug, Deserialize)]
struct SseContentBlockStop {
    index: usize,
}

#[derive(Debug, Deserialize)]
struct SseMessageDelta {
    delta: SseMessageDeltaInner,
    usage: Usage,
}

#[derive(Debug, Deserialize)]
struct SseMessageDeltaInner {
    stop_reason: Option<String>,
}

// --- Client ---

#[derive(Clone)]
pub struct AnthropicClient {
    client: reqwest::Client,
    api_key: String,
    base_url: String,
}

impl AnthropicClient {
    pub fn new(api_key: String) -> std::result::Result<Self, ApiError> {
        let api_key = api_key.trim().to_string();
        // Validate the key can become an HTTP header value
        HeaderValue::from_str(&api_key).map_err(|_| ApiError::InvalidApiKey)?;
        Ok(Self {
            client: reqwest::Client::new(),
            api_key,
            base_url: "https://api.anthropic.com".to_string(),
        })
    }

    /// Override the base URL (useful for testing with a mock server).
    pub fn with_base_url(mut self, base_url: String) -> Self {
        self.base_url = base_url;
        self
    }

    fn headers(&self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-api-key", HeaderValue::from_str(&self.api_key).expect("validated in new()"));
        headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers
    }

    pub async fn send_messages(&self, request: &MessagesRequest) -> Result<MessagesResponse> {
        let url = format!("{}/v1/messages", self.base_url);
        let max_retries = 5;
        let mut attempt = 0;

        loop {
            attempt += 1;
            let response = self
                .client
                .post(&url)
                .headers(self.headers())
                .json(request)
                .send()
                .await?;

            let status = response.status();
            if status.is_success() {
                let body = response.text().await?;
                let parsed: MessagesResponse = serde_json::from_str(&body)?;
                return Ok(parsed);
            }

            let status_code = status.as_u16();

            // Retry on 429 (rate limit) and 529 (overloaded)
            if (status_code == 429 || status_code == 529) && attempt <= max_retries {
                // Parse retry-after header, default to exponential backoff
                let retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or_else(|| {
                        // Exponential backoff: 15, 30, 60, 120, 240, 480, 960 seconds (capped)
                        let shift = (attempt - 1).min(6);
                        15u64 * (1 << shift)
                    });

                tracing::warn!(
                    status = status_code,
                    attempt = attempt,
                    retry_after_secs = retry_after,
                    "Rate limited, retrying after backoff"
                );
                tokio::time::sleep(std::time::Duration::from_secs(retry_after)).await;
                continue;
            }

            let body = response.text().await.unwrap_or_default();
            return Err(ApiError::ApiResponse {
                status: status_code,
                message: body,
            });
        }
    }

    pub async fn send_messages_stream(
        &self,
        request: &MessagesRequest,
    ) -> Result<Pin<Box<dyn Stream<Item = std::result::Result<StreamEvent, ApiError>> + Send>>> {
        let mut stream_request = request.clone();
        stream_request.stream = true;

        let url = format!("{}/v1/messages", self.base_url);
        let response = self
            .client
            .post(&url)
            .headers(self.headers())
            .json(&stream_request)
            .send()
            .await?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(ApiError::ApiResponse {
                status: status.as_u16(),
                message: body,
            });
        }

        let byte_stream = response.bytes_stream();
        let event_stream = parse_sse_stream(byte_stream);
        Ok(Box::pin(event_stream))
    }
}

/// Parse a byte stream of SSE events into StreamEvents.
fn parse_sse_stream(
    byte_stream: impl Stream<Item = std::result::Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> impl Stream<Item = std::result::Result<StreamEvent, ApiError>> + Send {
    let buffer = String::new();

    futures::stream::unfold(
        (Box::pin(byte_stream) as Pin<Box<dyn Stream<Item = std::result::Result<bytes::Bytes, reqwest::Error>> + Send>>, buffer),
        move |(mut stream, mut buf)| async move {
            loop {
                // Check if we have a complete event in the buffer
                if let Some(event) = extract_sse_event(&mut buf) {
                    if let Some(parsed) = parse_sse_event(&event) {
                        return Some((parsed, (stream, buf)));
                    }
                    // If parse returned None (e.g., for ping), continue looking
                    continue;
                }

                // Cap buffer size to prevent OOM on malformed streams.
                const MAX_SSE_BUFFER: usize = 10 * 1024 * 1024; // 10 MB
                if buf.len() > MAX_SSE_BUFFER {
                    return Some((
                        Err(ApiError::Stream("SSE buffer overflow: no event separator found within 10 MB".into())),
                        (stream, buf),
                    ));
                }

                // Need more data from the stream
                match futures::StreamExt::next(&mut stream).await {
                    Some(Ok(bytes)) => {
                        buf.push_str(&String::from_utf8_lossy(&bytes));
                    }
                    Some(Err(e)) => {
                        return Some((Err(ApiError::Request(e)), (stream, buf)));
                    }
                    None => return None, // Stream ended
                }
            }
        },
    )
}

/// Extract a single SSE event from the buffer, if a complete one exists.
fn extract_sse_event(buf: &mut String) -> Option<SseRawEvent> {
    // SSE events are separated by double newlines
    let separator = "\n\n";
    if let Some(pos) = buf.find(separator) {
        let event_str = buf[..pos].to_string();
        *buf = buf[pos + separator.len()..].to_string();

        let mut event_type = None;
        let mut data = None;

        for line in event_str.lines() {
            if let Some(val) = line.strip_prefix("event: ") {
                event_type = Some(val.to_string());
            } else if let Some(val) = line.strip_prefix("data: ") {
                data = Some(val.to_string());
            }
        }

        Some(SseRawEvent { event_type, data })
    } else {
        None
    }
}

#[derive(Debug)]
struct SseRawEvent {
    event_type: Option<String>,
    data: Option<String>,
}

/// Parse an SSE raw event into a StreamEvent.
fn parse_sse_event(raw: &SseRawEvent) -> Option<std::result::Result<StreamEvent, ApiError>> {
    let event_type = raw.event_type.as_deref()?;
    let data = raw.data.as_deref().unwrap_or("{}");

    match event_type {
        "message_start" => {
            match serde_json::from_str::<SseMessageStart>(data) {
                Ok(msg) => Some(Ok(StreamEvent::MessageStart { message: msg.message })),
                Err(e) => Some(Err(ApiError::Json(e))),
            }
        }
        "content_block_start" => {
            match serde_json::from_str::<SseContentBlockStart>(data) {
                Ok(cb) => Some(Ok(StreamEvent::ContentBlockStart {
                    index: cb.index,
                    content_block: cb.content_block,
                })),
                Err(e) => Some(Err(ApiError::Json(e))),
            }
        }
        "content_block_delta" => {
            match serde_json::from_str::<SseContentBlockDelta>(data) {
                Ok(cb) => Some(Ok(StreamEvent::ContentBlockDelta {
                    index: cb.index,
                    delta: cb.delta,
                })),
                Err(e) => Some(Err(ApiError::Json(e))),
            }
        }
        "content_block_stop" => {
            match serde_json::from_str::<SseContentBlockStop>(data) {
                Ok(cb) => Some(Ok(StreamEvent::ContentBlockStop { index: cb.index })),
                Err(e) => Some(Err(ApiError::Json(e))),
            }
        }
        "message_delta" => {
            match serde_json::from_str::<SseMessageDelta>(data) {
                Ok(md) => Some(Ok(StreamEvent::MessageDelta {
                    stop_reason: md.delta.stop_reason,
                    usage: md.usage,
                })),
                Err(e) => Some(Err(ApiError::Json(e))),
            }
        }
        "message_stop" => Some(Ok(StreamEvent::MessageStop)),
        "ping" => Some(Ok(StreamEvent::Ping)),
        _ => None, // Unknown event type, skip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_messages_request() {
        let req = MessagesRequest::new("claude-opus-4-5-20250929")
            .system("You are a helpful assistant.")
            .user("Hello")
            .max_tokens(1024);
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["model"], "claude-opus-4-5-20250929");
        assert_eq!(json["max_tokens"], 1024);
        assert_eq!(json["system"], "You are a helpful assistant.");
        assert_eq!(json["messages"][0]["role"], "user");
        assert_eq!(json["messages"][0]["content"][0]["type"], "text");
        assert_eq!(json["messages"][0]["content"][0]["text"], "Hello");
        // stream should not be present when false
        assert!(json.get("stream").is_none());
        // tools should not be present when empty
        assert!(json.get("tools").is_none());
    }

    #[test]
    fn test_build_messages_request_with_tools() {
        let tool = ToolDefinition {
            name: "file_read".to_string(),
            description: "Read a file".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"}
                },
                "required": ["path"]
            }),
        };
        let req = MessagesRequest::new("claude-opus-4-5-20250929")
            .user("Read src/main.rs")
            .add_tool(tool);
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["tools"][0]["name"], "file_read");
        assert_eq!(json["tools"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn test_build_request_with_conversation() {
        let req = MessagesRequest::new("claude-opus-4-5-20250929")
            .user("Hello")
            .assistant("Hi there!")
            .user("How are you?");
        let json = serde_json::to_value(&req).unwrap();
        let msgs = json["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(msgs[2]["role"], "user");
    }

    #[test]
    fn test_build_request_with_tool_result() {
        let req = MessagesRequest::new("claude-opus-4-5-20250929")
            .user("Read the file")
            .tool_result("tu_1", "file contents here");
        let json = serde_json::to_value(&req).unwrap();
        let msgs = json["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["content"][0]["type"], "tool_result");
        assert_eq!(msgs[1]["content"][0]["tool_use_id"], "tu_1");
    }

    #[test]
    fn test_parse_text_response() {
        let json = r#"{
            "id": "msg_123",
            "type": "message",
            "role": "assistant",
            "content": [{"type": "text", "text": "Hello!"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 10, "output_tokens": 5}
        }"#;
        let response: MessagesResponse = serde_json::from_str(json).unwrap();
        assert_eq!(response.id, "msg_123");
        assert_eq!(response.stop_reason, Some("end_turn".to_string()));
        assert!(response.has_text());
        assert!(!response.has_tool_use());
        assert_eq!(response.text(), "Hello!");
        assert_eq!(response.usage.input_tokens, 10);
        assert_eq!(response.usage.output_tokens, 5);
    }

    #[test]
    fn test_parse_tool_use_response() {
        let json = r#"{
            "id": "msg_456",
            "type": "message",
            "role": "assistant",
            "content": [
                {"type": "text", "text": "Let me read that file."},
                {"type": "tool_use", "id": "tu_1", "name": "file_read", "input": {"path": "src/main.rs"}}
            ],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 20, "output_tokens": 15}
        }"#;
        let response: MessagesResponse = serde_json::from_str(json).unwrap();
        assert!(response.has_text());
        assert!(response.has_tool_use());
        assert_eq!(response.text(), "Let me read that file.");
        let tool_calls = response.tool_use_blocks();
        assert_eq!(tool_calls.len(), 1);
        assert_eq!(tool_calls[0].name, "file_read");
        assert_eq!(tool_calls[0].id, "tu_1");
        assert_eq!(tool_calls[0].input["path"], "src/main.rs");
    }

    #[test]
    fn test_parse_multiple_tool_use_blocks() {
        let json = r#"{
            "id": "msg_789",
            "type": "message",
            "role": "assistant",
            "content": [
                {"type": "tool_use", "id": "tu_1", "name": "file_read", "input": {"path": "a.rs"}},
                {"type": "tool_use", "id": "tu_2", "name": "file_read", "input": {"path": "b.rs"}}
            ],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 30, "output_tokens": 20}
        }"#;
        let response: MessagesResponse = serde_json::from_str(json).unwrap();
        let tool_calls = response.tool_use_blocks();
        assert_eq!(tool_calls.len(), 2);
        assert_eq!(tool_calls[0].id, "tu_1");
        assert_eq!(tool_calls[1].id, "tu_2");
    }

    #[test]
    fn test_tool_definition_schema() {
        let tool = ToolDefinition {
            name: "file_read".to_string(),
            description: "Read a file".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path to read"}
                },
                "required": ["path"]
            }),
        };
        let json = serde_json::to_value(&tool).unwrap();
        assert_eq!(json["name"], "file_read");
        assert_eq!(json["description"], "Read a file");
        assert_eq!(json["input_schema"]["type"], "object");
        assert!(json["input_schema"]["properties"]["path"].is_object());
        assert_eq!(json["input_schema"]["required"][0], "path");
    }

    #[test]
    fn test_content_block_text_serialization() {
        let block = ContentBlock::Text { text: "hello".to_string() };
        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["type"], "text");
        assert_eq!(json["text"], "hello");
    }

    #[test]
    fn test_content_block_tool_use_serialization() {
        let block = ContentBlock::ToolUse {
            id: "tu_1".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({"command": "ls"}),
        };
        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["type"], "tool_use");
        assert_eq!(json["id"], "tu_1");
        assert_eq!(json["name"], "bash");
        assert_eq!(json["input"]["command"], "ls");
    }

    #[test]
    fn test_empty_response_text() {
        let json = r#"{
            "id": "msg_empty",
            "type": "message",
            "role": "assistant",
            "content": [],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 5, "output_tokens": 0}
        }"#;
        let response: MessagesResponse = serde_json::from_str(json).unwrap();
        assert!(!response.has_text());
        assert!(!response.has_tool_use());
        assert_eq!(response.text(), "");
        assert!(response.tool_use_blocks().is_empty());
    }

    #[test]
    fn test_usage_deserialization() {
        let json = r#"{"input_tokens": 100, "output_tokens": 50}"#;
        let usage: Usage = serde_json::from_str(json).unwrap();
        assert_eq!(usage.input_tokens, 100);
        assert_eq!(usage.output_tokens, 50);
    }

    #[test]
    fn test_delta_text_deserialization() {
        let json = r#"{"type": "text_delta", "text": "Hello"}"#;
        let delta: Delta = serde_json::from_str(json).unwrap();
        match delta {
            Delta::TextDelta { text } => assert_eq!(text, "Hello"),
            _ => panic!("Expected TextDelta"),
        }
    }

    #[test]
    fn test_delta_input_json_deserialization() {
        let json = r#"{"type": "input_json_delta", "partial_json": "{\"path\":"}"#;
        let delta: Delta = serde_json::from_str(json).unwrap();
        match delta {
            Delta::InputJsonDelta { partial_json } => assert_eq!(partial_json, "{\"path\":"),
            _ => panic!("Expected InputJsonDelta"),
        }
    }

    #[test]
    fn test_sse_event_parsing_message_start() {
        let raw = SseRawEvent {
            event_type: Some("message_start".to_string()),
            data: Some(r#"{"type":"message_start","message":{"id":"msg_1","content":[],"stop_reason":null,"usage":{"input_tokens":10,"output_tokens":0}}}"#.to_string()),
        };
        let result = parse_sse_event(&raw).unwrap().unwrap();
        match result {
            StreamEvent::MessageStart { message } => {
                assert_eq!(message.id, "msg_1");
            }
            _ => panic!("Expected MessageStart"),
        }
    }

    #[test]
    fn test_sse_event_parsing_content_block_start() {
        let raw = SseRawEvent {
            event_type: Some("content_block_start".to_string()),
            data: Some(r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#.to_string()),
        };
        let result = parse_sse_event(&raw).unwrap().unwrap();
        match result {
            StreamEvent::ContentBlockStart { index, content_block } => {
                assert_eq!(index, 0);
                assert!(matches!(content_block, ContentBlock::Text { .. }));
            }
            _ => panic!("Expected ContentBlockStart"),
        }
    }

    #[test]
    fn test_sse_event_parsing_content_block_delta() {
        let raw = SseRawEvent {
            event_type: Some("content_block_delta".to_string()),
            data: Some(r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}"#.to_string()),
        };
        let result = parse_sse_event(&raw).unwrap().unwrap();
        match result {
            StreamEvent::ContentBlockDelta { index, delta } => {
                assert_eq!(index, 0);
                match delta {
                    Delta::TextDelta { text } => assert_eq!(text, "Hello"),
                    _ => panic!("Expected TextDelta"),
                }
            }
            _ => panic!("Expected ContentBlockDelta"),
        }
    }

    #[test]
    fn test_sse_event_parsing_message_delta() {
        let raw = SseRawEvent {
            event_type: Some("message_delta".to_string()),
            data: Some(r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"input_tokens":10,"output_tokens":25}}"#.to_string()),
        };
        let result = parse_sse_event(&raw).unwrap().unwrap();
        match result {
            StreamEvent::MessageDelta { stop_reason, usage } => {
                assert_eq!(stop_reason, Some("end_turn".to_string()));
                assert_eq!(usage.output_tokens, 25);
            }
            _ => panic!("Expected MessageDelta"),
        }
    }

    #[test]
    fn test_sse_event_parsing_message_stop() {
        let raw = SseRawEvent {
            event_type: Some("message_stop".to_string()),
            data: Some("{}".to_string()),
        };
        let result = parse_sse_event(&raw).unwrap().unwrap();
        assert!(matches!(result, StreamEvent::MessageStop));
    }

    #[test]
    fn test_sse_event_parsing_ping() {
        let raw = SseRawEvent {
            event_type: Some("ping".to_string()),
            data: Some("{}".to_string()),
        };
        let result = parse_sse_event(&raw).unwrap().unwrap();
        assert!(matches!(result, StreamEvent::Ping));
    }

    #[test]
    fn test_extract_sse_event() {
        let mut buf = "event: message_start\ndata: {\"hello\":true}\n\nremaining".to_string();
        let event = extract_sse_event(&mut buf).unwrap();
        assert_eq!(event.event_type.as_deref(), Some("message_start"));
        assert_eq!(event.data.as_deref(), Some("{\"hello\":true}"));
        assert_eq!(buf, "remaining");
    }

    #[test]
    fn test_extract_sse_event_incomplete() {
        let mut buf = "event: message_start\ndata: {\"hello\":true}".to_string();
        let event = extract_sse_event(&mut buf);
        assert!(event.is_none());
        // Buffer should be unchanged
        assert_eq!(buf, "event: message_start\ndata: {\"hello\":true}");
    }

    #[test]
    fn test_backoff_overflow_protection() {
        // Verify that capping the shift at 6 prevents overflow and gives the expected max
        let max_backoff = 15u64 * (1u64 << 6u32);
        assert_eq!(max_backoff, 960);
        // Verify no overflow for large attempt values (e.g., attempt = 100)
        let attempt: u64 = 100;
        let shift = (attempt - 1).min(6);
        let backoff = 15u64 * (1u64 << shift);
        assert_eq!(backoff, 960);
    }

    #[test]
    fn test_client_clone() {
        let client = AnthropicClient::new("sk-test".to_string()).unwrap();
        let cloned = client.clone();
        assert_eq!(cloned.base_url, client.base_url);
        assert_eq!(cloned.api_key, client.api_key);
    }

    #[test]
    fn test_client_construction() {
        let client = AnthropicClient::new("sk-test-key".to_string()).unwrap();
        assert_eq!(client.api_key, "sk-test-key");
        assert_eq!(client.base_url, "https://api.anthropic.com");
    }

    #[test]
    fn test_client_custom_base_url() {
        let client = AnthropicClient::new("sk-test-key".to_string()).unwrap()
            .with_base_url("http://localhost:8080".to_string());
        assert_eq!(client.base_url, "http://localhost:8080");
    }

    #[test]
    fn test_headers() {
        let client = AnthropicClient::new("sk-test-key".to_string()).unwrap();
        let headers = client.headers();
        assert_eq!(headers.get("x-api-key").unwrap(), "sk-test-key");
        assert_eq!(headers.get("anthropic-version").unwrap(), "2023-06-01");
        assert_eq!(headers.get("content-type").unwrap(), "application/json");
    }
}
