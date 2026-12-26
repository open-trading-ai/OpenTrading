// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! LLM client: provider-agnostic trait and implementations.
//! Router selects which provider/model to use per request.

mod anthropic;
mod billing;

/// Returns valid JSON for tool-call arguments so providers do not reject truncated model output.
pub(crate) fn sanitize_tool_arguments(arguments: &str) -> String {
    let s = arguments.trim();
    if s.is_empty() {
        return "{}".to_string();
    }
    serde_json::from_str::<serde_json::Value>(s).map_or_else(
        |_| "{}".to_string(),
        |v| serde_json::to_string(&v).unwrap_or_else(|_| "{}".to_string()),
    )
}

mod error;
mod gemini;
mod image;
mod input_guard;
mod mcp_client;
mod model_quota;
mod models_catalog;
mod ollama;
mod openai;
mod openai_compat;
mod providers;
mod recommendations;
mod registry;
mod router;
mod token_estimate;
mod tools;
mod zai_models;

pub use anthropic::AnthropicClient;
pub use billing::{ModelBilling, openrouter_billing_from_pricing, resolve_model_billing};
pub use error::{LlmError, LlmErrorKind, format_provider_http_error};
pub use gemini::GeminiClient;
pub use image::{
    GlobalIllustrationConfig, IllustrationApiConfig, IllustrationEditParams,
    default_illustration_model, edit_image, resolve_global_illustration_config,
    resolve_illustration_model, server_illustration_available,
};
pub use input_guard::{
    GUARD_REFUSAL_MESSAGE, GuardDecision, llm_guard_enabled, llm_guard_log_only, scan_model_output,
    scan_user_input,
};
pub use mcp_client::McpClient;
pub use model_quota::quota_summary_for_model;
pub use models_catalog::catalog_model_supports_tools;
pub use ollama::OllamaClient;
pub use openai::OpenAiClient;
pub use openai_compat::{
    OpenAiCompatibleClient, list_public_openrouter_models, list_public_provider_models,
    model_supports_local_tools, provider_has_public_model_catalog,
};
pub use providers::{
    DEFAULT_OLLAMA_BASE_URL, PROVIDER_CATALOG, ProviderKind, ProviderSpec, catalog,
    get_provider_spec, is_known_provider_id, normalize_provider_id,
};
pub use recommendations::{
    LlmModelRole, ModelRecommendationFlags, is_recommended, recommendation_flags,
};
pub use registry::{RouterCredentials, build_router, demo_keys_enabled, provider_has_credentials};
pub use router::{LlmProvider, LlmRouter, LlmRouterBuilder};
pub use token_estimate::{
    InputTokenEstimate, append_token_estimate_log_block, estimate_chat_request_input_tokens,
    estimate_messages_input_tokens,
};
pub use tools::{ToolProvider, chat_with_tools};

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

/// Per-model capability flags for UI filtering.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelCapabilities {
    #[serde(default = "default_true")]
    pub chat: bool,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub tools: bool,
}

const fn default_true() -> bool {
    true
}

/// Model id and display label for provider model lists.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmModelEntry {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ModelCapabilities>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub billing: Option<ModelBilling>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_limit_tier: Option<String>,
}

impl LlmModelEntry {
    /// Builds a model list entry without token limit metadata.
    #[must_use]
    pub fn with_capabilities(
        id: impl Into<String>,
        label: impl Into<String>,
        capabilities: Option<ModelCapabilities>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            capabilities,
            max_input_tokens: None,
            max_output_tokens: None,
            billing: None,
            rate_limit_tier: None,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmRole {
    System,
    User,
    Assistant,
    Tool,
}

/// Definition of a tool (function) the model can call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolDef {
    pub name: String,
    pub description: String,
    /// JSON Schema for parameters (object with "type", "properties", "required", etc.).
    #[serde(default)]
    pub parameters: JsonValue,
}

/// A tool call returned by the model (id, name, and JSON arguments string).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// Base64-encoded image for multimodal user messages.
#[derive(Debug, Clone, Default)]
pub struct LlmMessageImages {
    /// Base64 strings (no data URL prefix); sent as image parts with the user message.
    pub base64: Vec<String>,
}

/// A single chat message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmMessage {
    pub role: LlmRole,
    pub content: String,
    /// Optional images for user messages; sent as multimodal content (text + image parts).
    #[serde(skip)]
    pub images: Option<LlmMessageImages>,
    /// Present when the assistant responded with tool calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<LlmToolCall>>,
    /// When role is `Tool`, links this result to the tool call by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl LlmMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: LlmRole::System,
            content: content.into(),
            images: None,
            tool_calls: None,
            tool_call_id: None,
        }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: LlmRole::User,
            content: content.into(),
            images: None,
            tool_calls: None,
            tool_call_id: None,
        }
    }
    pub fn user_with_images(content: impl Into<String>, base64_images: Vec<String>) -> Self {
        Self {
            role: LlmRole::User,
            content: content.into(),
            images: if base64_images.is_empty() {
                None
            } else {
                Some(LlmMessageImages {
                    base64: base64_images,
                })
            },
            tool_calls: None,
            tool_call_id: None,
        }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: LlmRole::Assistant,
            content: content.into(),
            images: None,
            tool_calls: None,
            tool_call_id: None,
        }
    }
    /// Tool result message (content = result text, `tool_call_id` = id of the call this answers).
    pub fn tool_result(content: impl Into<String>, tool_call_id: impl Into<String>) -> Self {
        Self {
            role: LlmRole::Tool,
            content: content.into(),
            images: None,
            tool_calls: None,
            tool_call_id: Some(tool_call_id.into()),
        }
    }
}

/// Token usage reported by the provider for one completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LlmUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
}

/// Response from a chat completion.
#[derive(Debug, Clone)]
pub struct LlmResponse {
    pub message: LlmMessage,
    pub finish_reason: String,
    pub usage: Option<LlmUsage>,
}

/// One item from a streaming chat response.
#[derive(Debug, Clone)]
pub enum ChatStreamItem {
    Content(String),
    Usage(LlmUsage),
}

/// Stream of content chunks and optional usage from a streaming chat response.
pub type ChatStream = std::pin::Pin<
    Box<dyn futures_util::stream::Stream<Item = Result<ChatStreamItem, LlmError>> + Send>,
>;

/// Client for chat completions used by provider-specific implementations and router.
#[async_trait::async_trait]
pub trait LlmClient: Send + Sync {
    /// Catalog provider id (e.g. `ollama`, `groq`).
    fn provider_id(&self) -> &'static str;

    /// Run one chat turn. `tools`: optional tool definitions; `model`: model name for this request.
    async fn chat(
        &self,
        messages: &[LlmMessage],
        tools: Option<&[LlmToolDef]>,
        model: &str,
    ) -> Result<LlmResponse, LlmError>;

    /// Stream chat response chunks. Default returns `None` (no streaming).
    fn chat_stream(&self, _messages: &[LlmMessage], _model: &str) -> Option<ChatStream> {
        None
    }

    /// Lists models from the provider API.
    ///
    /// # Errors
    ///
    /// Returns `LlmError` when listing fails.
    async fn list_models(&self) -> Result<Vec<LlmModelEntry>, LlmError> {
        Ok(Vec::new())
    }
}
