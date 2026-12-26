// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! OpenAI-compatible chat API client (Groq, `OpenRouter`, Z.ai, etc.).

use crate::{
    ChatStream, ChatStreamItem, LlmClient, LlmError, LlmMessage, LlmModelEntry, LlmResponse,
    LlmRole, LlmToolCall, LlmToolDef, LlmUsage, ModelBilling, ModelCapabilities,
    format_provider_http_error, openrouter_billing_from_pricing,
    providers::catalog::get_provider_spec, zai_models::list_zai_models,
};
use futures_util::StreamExt;
use reqwest::{Client, RequestBuilder};
use serde::Deserialize;
use std::pin::pin;
use tokio_stream::wrappers::ReceiverStream;

const STREAM_BUFFER: usize = 16;
const OPENROUTER_PUBLIC_MODELS_URL: &str = "https://openrouter.ai/api/v1/models";
const APP_TITLE: &str = "Open Trading";
const APP_HTTP_REFERER: &str = "https://open-trading.local";

/// Returns true when the provider exposes a model catalog without API credentials.
#[must_use]
pub fn provider_has_public_model_catalog(provider_id: &str) -> bool {
    provider_id == "openrouter"
}

/// Fetches the `OpenRouter` model catalog from the public endpoint (no API key).
///
/// # Errors
///
/// Returns `LlmError` when the HTTP request fails or the response is not successful JSON.
pub async fn list_public_openrouter_models() -> Result<Vec<LlmModelEntry>, LlmError> {
    let client = Client::new();
    let res = client
        .get(OPENROUTER_PUBLIC_MODELS_URL)
        .header("HTTP-Referer", APP_HTTP_REFERER)
        .header("X-Title", APP_TITLE)
        .send()
        .await?;
    parse_openrouter_models_list(res).await
}

/// Fetches models from a provider's public catalog endpoint.
///
/// # Errors
///
/// Returns `LlmError` when the provider has no public catalog or the request fails.
pub async fn list_public_provider_models(
    provider_id: &str,
) -> Result<Vec<LlmModelEntry>, LlmError> {
    if provider_id == "openrouter" {
        list_public_openrouter_models().await
    } else {
        Err(LlmError::Provider(format!(
            "Provider {provider_id} has no public model catalog"
        )))
    }
}

async fn parse_openrouter_models_list(
    res: reqwest::Response,
) -> Result<Vec<LlmModelEntry>, LlmError> {
    let status = res.status();
    let text = res.text().await?;
    if !status.is_success() {
        return Err(format_provider_http_error("openrouter", status, &text));
    }
    let parsed: OpenAiModelsListNamed = serde_json::from_str(&text)?;
    let mut models: Vec<LlmModelEntry> = parsed
        .data
        .into_iter()
        .map(openrouter_model_row_to_entry)
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

fn openrouter_model_row_to_entry(m: OpenAiModelNamedRow) -> LlmModelEntry {
    let label = m
        .name
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| humanize_model_id(&m.id));
    let billing = m.pricing.as_ref().map_or_else(
        || {
            if m.id.ends_with(":free") {
                Some(ModelBilling::Free)
            } else {
                None
            }
        },
        |p| openrouter_billing_from_pricing(&m.id, &p.prompt, &p.completion),
    );
    LlmModelEntry {
        id: m.id.clone(),
        label,
        capabilities: Some(capabilities_for_openai_compat_model(
            OpenAiCompatFlavor::OpenRouter,
            &m.id,
        )),
        max_input_tokens: None,
        max_output_tokens: None,
        billing,
        rate_limit_tier: None,
    }
}

/// Flavor-specific HTTP behavior for OpenAI-compatible hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiCompatFlavor {
    OpenAi,
    Groq,
    OpenRouter,
    Cerebras,
    HuggingFace,
    Mistral,
    Zai,
    Cohere,
    Xai,
    Moonshot,
    Custom,
}

impl OpenAiCompatFlavor {
    #[must_use]
    pub fn from_provider_id(id: &str) -> Self {
        match id {
            "openai" => Self::OpenAi,
            "groq" => Self::Groq,
            "openrouter" => Self::OpenRouter,
            "cerebras" => Self::Cerebras,
            "huggingface" => Self::HuggingFace,
            "mistral" | "mistral-scale" => Self::Mistral,
            "zai" | "zai-pro" => Self::Zai,
            "cohere" => Self::Cohere,
            "xai" => Self::Xai,
            "moonshot" => Self::Moonshot,
            _ => Self::Custom,
        }
    }
}

/// OpenAI-compatible chat client with per-provider headers and model listing.
pub struct OpenAiCompatibleClient {
    client: Client,
    provider_id: &'static str,
    flavor: OpenAiCompatFlavor,
    base_url: String,
    api_key: String,
}

impl OpenAiCompatibleClient {
    #[must_use]
    pub fn new(provider_id: &'static str, api_key: String, base_url: impl Into<String>) -> Self {
        let flavor = OpenAiCompatFlavor::from_provider_id(provider_id);
        Self {
            client: Client::new(),
            flavor,
            provider_id,
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key,
        }
    }

    #[must_use]
    pub fn for_catalog_provider(provider_id: &str, api_key: String) -> Option<Self> {
        let spec = get_provider_spec(provider_id)?;
        if spec.kind != crate::providers::ProviderKind::OpenAiCompatible {
            return None;
        }
        Some(Self::new(spec.id, api_key, spec.default_base_url))
    }

    #[must_use]
    pub fn with_base_url(self, base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            ..self
        }
    }

    #[must_use]
    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    fn models_url(&self) -> String {
        format!("{}/models", self.base_url)
    }

    fn apply_auth(&self, builder: RequestBuilder) -> RequestBuilder {
        builder
            .header("Authorization", format!("Bearer {}", self.api_key))
            .header("Content-Type", "application/json")
    }

    fn apply_extra_headers(&self, builder: RequestBuilder) -> RequestBuilder {
        let builder = match self.flavor {
            OpenAiCompatFlavor::OpenRouter => builder
                .header("HTTP-Referer", APP_HTTP_REFERER)
                .header("X-Title", APP_TITLE),
            _ => builder,
        };
        self.apply_auth(builder)
    }

    /// Lists chat models from the provider API.
    ///
    /// # Errors
    ///
    /// Returns `LlmError` when the HTTP request fails or the response is not successful JSON.
    pub async fn list_chat_models(&self) -> Result<Vec<LlmModelEntry>, LlmError> {
        if self.flavor == OpenAiCompatFlavor::Zai {
            return list_zai_models(self.provider_id);
        }
        let res = self
            .apply_extra_headers(self.client.get(self.models_url()))
            .send()
            .await?;
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            return Err(format_provider_http_error(self.provider_id, status, &text));
        }
        if self.flavor == OpenAiCompatFlavor::OpenRouter {
            let parsed: OpenAiModelsListNamed = serde_json::from_str(&text)?;
            let mut models: Vec<LlmModelEntry> = parsed
                .data
                .into_iter()
                .map(openrouter_model_row_to_entry)
                .collect();
            models.sort_by(|a, b| a.id.cmp(&b.id));
            return Ok(models);
        }
        if self.flavor == OpenAiCompatFlavor::Mistral {
            return parse_mistral_models_list(&text);
        }
        let parsed: OpenAiModelsList = serde_json::from_str(&text)?;
        let mut models: Vec<LlmModelEntry> = parsed
            .data
            .into_iter()
            .filter(|m| self.flavor != OpenAiCompatFlavor::OpenAi || is_openai_chat_model(&m.id))
            .map(|m| {
                LlmModelEntry::with_capabilities(
                    m.id.clone(),
                    humanize_model_id(&m.id),
                    Some(capabilities_for_openai_compat_model(self.flavor, &m.id)),
                )
            })
            .collect();
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
    }
}

#[derive(Deserialize)]
struct OpenAiModelsList {
    data: Vec<OpenAiModelIdRow>,
}

#[derive(Deserialize)]
struct OpenAiModelsListNamed {
    data: Vec<OpenAiModelNamedRow>,
}

#[derive(Deserialize)]
struct OpenAiModelIdRow {
    id: String,
}

#[derive(Deserialize)]
struct OpenAiModelNamedRow {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    pricing: Option<OpenRouterPricingRow>,
}

#[derive(Deserialize)]
struct OpenRouterPricingRow {
    prompt: String,
    completion: String,
}

#[derive(Deserialize)]
struct MistralModelsList {
    data: Vec<MistralModelRow>,
}

#[derive(Deserialize)]
struct MistralModelRow {
    id: String,
    #[serde(default)]
    capabilities: Option<MistralModelCapabilities>,
}

#[derive(Deserialize)]
struct MistralModelCapabilities {
    #[serde(default)]
    completion_chat: bool,
    #[serde(default)]
    vision: bool,
    #[serde(default)]
    function_calling: bool,
}

fn parse_mistral_models_list(text: &str) -> Result<Vec<LlmModelEntry>, LlmError> {
    let parsed: MistralModelsList = serde_json::from_str(text)?;
    let mut models: Vec<LlmModelEntry> = parsed
        .data
        .into_iter()
        .filter(|m| m.capabilities.as_ref().is_some_and(|c| c.completion_chat))
        .map(|m| mistral_model_row_to_entry(&m))
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

fn mistral_model_row_to_entry(m: &MistralModelRow) -> LlmModelEntry {
    let caps = m.capabilities.as_ref();
    LlmModelEntry {
        id: m.id.clone(),
        label: humanize_model_id(&m.id),
        capabilities: Some(ModelCapabilities {
            chat: true,
            vision: caps.is_some_and(|c| c.vision),
            tools: caps.is_some_and(|c| c.function_calling),
        }),
        max_input_tokens: None,
        max_output_tokens: None,
        billing: None,
        rate_limit_tier: None,
    }
}

#[derive(Deserialize)]
struct OpenAiUsage {
    prompt_tokens: Option<u32>,
    completion_tokens: Option<u32>,
}

#[derive(Deserialize)]
struct OpenAiStreamChunk {
    choices: Option<Vec<OpenAiStreamChoice>>,
    usage: Option<OpenAiUsage>,
}

#[derive(Deserialize)]
struct OpenAiStreamChoice {
    delta: Option<OpenAiStreamDelta>,
}

#[derive(Deserialize)]
struct OpenAiStreamDelta {
    content: Option<String>,
}

const GROQ_VISION_MODELS: &[&str] = &[
    "meta-llama/llama-4-scout-17b-16e-instruct",
    "meta-llama/llama-4-maverick-17b-128e-instruct",
    "qwen/qwen3.8-27b",
    "llava-v1.5-7b-4096-preview",
];

fn capabilities_for_openai_compat_model(flavor: OpenAiCompatFlavor, id: &str) -> ModelCapabilities {
    ModelCapabilities {
        chat: true,
        vision: is_openai_compat_vision_model(flavor, id),
        tools: supports_local_tool_calling(flavor, id),
    }
}

/// Returns false for models that reject OpenAI-style `tools` in the request (e.g. Groq Compound).
#[must_use]
pub fn supports_local_tool_calling(flavor: OpenAiCompatFlavor, model_id: &str) -> bool {
    !(flavor == OpenAiCompatFlavor::Groq && is_groq_compound_model(model_id))
}

/// Returns false when the model cannot use OpenAI-style `tools` (Groq Compound, catalog `tools: false`, or unknown cloud models).
#[must_use]
pub fn model_supports_local_tools(provider_id: &str, model_id: &str) -> bool {
    let flavor = OpenAiCompatFlavor::from_provider_id(provider_id);
    if !supports_local_tool_calling(flavor, model_id) {
        return false;
    }
    if let Some(tools) = crate::catalog_model_supports_tools(provider_id, model_id) {
        return tools;
    }
    provider_id == "ollama"
}

fn is_groq_compound_model(id: &str) -> bool {
    let lower = id.to_lowercase();
    lower == "groq/compound" || lower == "groq/compound-mini"
}

fn is_openai_compat_vision_model(flavor: OpenAiCompatFlavor, id: &str) -> bool {
    let lower = id.to_lowercase();
    if lower.contains("whisper")
        || lower.contains("prompt-guard")
        || lower.contains("orpheus")
        || lower.contains("gpt-oss")
    {
        return false;
    }
    match flavor {
        OpenAiCompatFlavor::Groq => is_groq_vision_model(id),
        OpenAiCompatFlavor::OpenRouter
        | OpenAiCompatFlavor::HuggingFace
        | OpenAiCompatFlavor::Cohere
        | OpenAiCompatFlavor::Xai
        | OpenAiCompatFlavor::Moonshot => is_generic_multimodal_model_id(id),
        OpenAiCompatFlavor::Zai => is_zai_vision_model(id),
        _ => false,
    }
}

fn is_zai_vision_model(id: &str) -> bool {
    let lower = id.to_lowercase();
    lower.contains("glm-4.6v")
        || lower.contains("glm-5v")
        || lower.ends_with("v-flash")
        || lower.ends_with("v-flashx")
}

fn is_groq_vision_model(id: &str) -> bool {
    let lower = id.to_lowercase();
    if GROQ_VISION_MODELS.iter().any(|known| lower == *known) {
        return true;
    }
    (lower.contains("llama-4-scout") || lower.contains("llama-4-maverick"))
        || lower.starts_with("qwen/qwen3.8")
        || lower.contains("llava")
}

fn is_generic_multimodal_model_id(id: &str) -> bool {
    let lower = id.to_lowercase();
    lower.contains("llava")
        || lower.contains("vision")
        || lower.contains("-vl")
        || lower.contains("/vl")
        || lower.contains("pixtral")
        || lower.contains("llama-4-scout")
        || lower.contains("llama-4-maverick")
        || lower.contains("multimodal")
        || lower.contains("phi-4-multimodal")
}

fn is_openai_chat_model(id: &str) -> bool {
    let lower = id.to_lowercase();
    let chat_prefix = lower.starts_with("gpt-")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.starts_with("chatgpt-");
    if !chat_prefix {
        return false;
    }
    !lower.contains("embedding")
        && !lower.contains("whisper")
        && !lower.contains("tts")
        && !lower.contains("audio")
        && !lower.contains("realtime")
        && !lower.contains("transcribe")
        && !lower.contains("search")
}

fn humanize_model_id(id: &str) -> String {
    id.replace(['-', '/', ':'], " ")
        .split_whitespace()
        .map(|w| {
            w.chars().next().map_or_else(String::new, |c| {
                c.to_uppercase().chain(w.chars().skip(1)).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// OpenAI-compatible chat request JSON for non-streaming calls and token estimates.
#[must_use]
pub fn openai_chat_request_body(
    messages: &[LlmMessage],
    model: &str,
    tools: Option<&[LlmToolDef]>,
) -> serde_json::Value {
    build_openai_chat_body(messages, model, tools, false)
}

fn build_openai_chat_body(
    messages: &[LlmMessage],
    model: &str,
    tools: Option<&[LlmToolDef]>,
    stream: bool,
) -> serde_json::Value {
    let ms: Vec<serde_json::Value> = messages
        .iter()
        .map(|m| {
            let content = build_openai_content(m);
            let mut obj = serde_json::json!({
                "role": openai_role(m.role),
                "content": content,
            });
            if m.role == LlmRole::Tool
                && let Some(ref id) = m.tool_call_id
            {
                obj["tool_call_id"] = serde_json::json!(id);
            }
            if let Some(ref tc) = m.tool_calls {
                let arr: Vec<serde_json::Value> = tc
                    .iter()
                    .map(|t| {
                        let args = crate::sanitize_tool_arguments(&t.arguments);
                        serde_json::json!({
                            "id": t.id,
                            "type": "function",
                            "function": {
                                "name": t.name,
                                "arguments": args,
                            },
                        })
                    })
                    .collect();
                obj["tool_calls"] = serde_json::Value::Array(arr);
            }
            obj
        })
        .collect();

    let mut body = serde_json::json!({
        "model": model,
        "messages": ms,
    });
    if stream {
        body["stream"] = serde_json::json!(true);
    }
    if let Some(tools_ref) = tools {
        body["tools"] = openai_tools_json_value(tools_ref);
    }
    body
}

/// OpenAI-compatible `tools` array JSON for chat requests and token estimates.
#[must_use]
pub fn openai_tools_json_value(tools: &[LlmToolDef]) -> serde_json::Value {
    let tool_defs: Vec<serde_json::Value> = tools
        .iter()
        .map(|t| {
            serde_json::json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                },
            })
        })
        .collect();
    serde_json::Value::Array(tool_defs)
}

/// Compact JSON string of `tools[]` for tiktoken input estimates.
#[must_use]
pub fn openai_tools_json_string(tools: &[LlmToolDef]) -> String {
    serde_json::to_string(&openai_tools_json_value(tools)).unwrap_or_else(|_| "[]".to_string())
}

const fn openai_role(role: LlmRole) -> &'static str {
    match role {
        LlmRole::System => "system",
        LlmRole::User => "user",
        LlmRole::Assistant => "assistant",
        LlmRole::Tool => "tool",
    }
}

fn build_openai_content(m: &LlmMessage) -> serde_json::Value {
    let has_images = m.images.as_ref().is_some_and(|i| !i.base64.is_empty());
    if has_images {
        let images = m.images.as_ref().unwrap();
        let mut parts: Vec<serde_json::Value> = vec![serde_json::json!({
            "type": "text",
            "text": m.content,
        })];
        for b64 in &images.base64 {
            parts.push(serde_json::json!({
                "type": "image_url",
                "image_url": {
                    "url": format!("data:image/png;base64,{b64}"),
                },
            }));
        }
        serde_json::Value::Array(parts)
    } else {
        serde_json::Value::String(m.content.clone())
    }
}

#[derive(Deserialize)]
struct OpenAiChoice {
    message: OpenAiMessage,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct OpenAiMessage {
    role: String,
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<OpenAiToolCall>>,
}

#[derive(Deserialize)]
struct OpenAiToolCall {
    id: String,
    #[serde(rename = "type")]
    _kind: Option<String>,
    function: OpenAiToolCallFunction,
}

#[derive(Deserialize)]
struct OpenAiToolCallFunction {
    name: String,
    arguments: String,
}

#[derive(Deserialize)]
struct OpenAiResponse {
    choices: Vec<OpenAiChoice>,
    usage: Option<OpenAiUsage>,
}

fn map_openai_usage(usage: Option<OpenAiUsage>) -> Option<LlmUsage> {
    usage.and_then(|u| {
        let prompt_tokens = u.prompt_tokens?;
        Some(LlmUsage {
            prompt_tokens,
            completion_tokens: u.completion_tokens.unwrap_or(0),
        })
    })
}

fn parse_openai_response(provider_id: &str, text: &str) -> Result<LlmResponse, LlmError> {
    let parsed: OpenAiResponse = serde_json::from_str(text)?;
    let choice = parsed
        .choices
        .into_iter()
        .next()
        .ok_or_else(|| LlmError::Provider(format!("{provider_id}: no choices in response")))?;
    let role = match choice.message.role.as_str() {
        "system" => LlmRole::System,
        "user" => LlmRole::User,
        "tool" => LlmRole::Tool,
        _ => LlmRole::Assistant,
    };
    let content = choice.message.content.unwrap_or_default();
    let tool_calls = choice.message.tool_calls.map(|arr| {
        arr.into_iter()
            .map(|t| LlmToolCall {
                id: t.id,
                name: t.function.name,
                arguments: t.function.arguments,
            })
            .collect::<Vec<_>>()
    });
    let tool_calls = if tool_calls.as_ref().is_some_and(Vec::is_empty) {
        None
    } else {
        tool_calls
    };
    Ok(LlmResponse {
        message: LlmMessage {
            role,
            content,
            images: None,
            tool_calls,
            tool_call_id: None,
        },
        finish_reason: choice.finish_reason.unwrap_or_else(|| "stop".to_string()),
        usage: map_openai_usage(parsed.usage),
    })
}

#[async_trait::async_trait]
impl LlmClient for OpenAiCompatibleClient {
    fn provider_id(&self) -> &'static str {
        self.provider_id
    }

    async fn chat(
        &self,
        messages: &[LlmMessage],
        tools: Option<&[LlmToolDef]>,
        model: &str,
    ) -> Result<LlmResponse, LlmError> {
        let body = build_openai_chat_body(messages, model, tools, false);
        let res = self
            .apply_extra_headers(self.client.post(self.chat_url()))
            .json(&body)
            .send()
            .await?;
        let status = res.status();
        let text = res.text().await?;
        if !status.is_success() {
            return Err(format_provider_http_error(self.provider_id, status, &text));
        }
        parse_openai_response(self.provider_id, &text)
    }

    fn chat_stream(&self, messages: &[LlmMessage], model: &str) -> Option<ChatStream> {
        let client = self.client.clone();
        let url = self.chat_url();
        let provider_id = self.provider_id;
        let api_key = self.api_key.clone();
        let flavor = self.flavor;
        let body = build_openai_chat_body(messages, model, None, true);
        let (tx, rx) =
            tokio::sync::mpsc::channel::<Result<ChatStreamItem, LlmError>>(STREAM_BUFFER);

        tokio::spawn(async move {
            run_openai_stream_request(&client, &url, provider_id, &api_key, flavor, &body, tx)
                .await;
        });

        Some(Box::pin(ReceiverStream::new(rx)))
    }

    async fn list_models(&self) -> Result<Vec<LlmModelEntry>, LlmError> {
        self.list_chat_models().await
    }
}

async fn run_openai_stream_request(
    client: &Client,
    url: &str,
    provider_id: &str,
    api_key: &str,
    flavor: OpenAiCompatFlavor,
    body: &serde_json::Value,
    tx: tokio::sync::mpsc::Sender<Result<ChatStreamItem, LlmError>>,
) {
    let mut builder = client
        .post(url)
        .header("Authorization", format!("Bearer {api_key}"))
        .header("Content-Type", "application/json");
    if flavor == OpenAiCompatFlavor::OpenRouter {
        builder = builder
            .header("HTTP-Referer", APP_HTTP_REFERER)
            .header("X-Title", APP_TITLE);
    }
    let res = match builder.json(body).send().await {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(Err(LlmError::Request(e))).await;
            return;
        }
    };
    if !res.status().is_success() {
        let status = res.status();
        let text = res.text().await.unwrap_or_default();
        let _ = tx
            .send(Err(format_provider_http_error(provider_id, status, &text)))
            .await;
        return;
    }
    let mut stream = pin!(res.bytes_stream());
    let mut buf = Vec::new();
    while let Some(chunk) = stream.as_mut().next().await {
        match chunk {
            Ok(bytes) => {
                buf.extend(&bytes);
                while let Some(i) = buf.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=i).collect();
                    let line = String::from_utf8_lossy(&line[..line.len().saturating_sub(1)]);
                    let line = line.trim();
                    if line.is_empty() || line == "data: [DONE]" {
                        continue;
                    }
                    let payload = line.strip_prefix("data: ").unwrap_or(line);
                    if let Ok(parsed) = serde_json::from_str::<OpenAiStreamChunk>(payload) {
                        if let Some(usage) = map_openai_usage(parsed.usage)
                            && tx.send(Ok(ChatStreamItem::Usage(usage))).await.is_err()
                        {
                            return;
                        }
                        if let Some(choices) = parsed.choices {
                            for choice in choices {
                                if let Some(content) = choice
                                    .delta
                                    .and_then(|d| d.content)
                                    .filter(|c| !c.is_empty())
                                    && tx.send(Ok(ChatStreamItem::Content(content))).await.is_err()
                                {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(Err(LlmError::Request(e))).await;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_has_public_model_catalog_for_openrouter_only() {
        assert!(provider_has_public_model_catalog("openrouter"));
        assert!(!provider_has_public_model_catalog("cerebras"));
        assert!(!provider_has_public_model_catalog("groq"));
    }

    #[test]
    fn parse_openrouter_style_models_list() {
        let json = r#"{"data":[{"id":"meta-llama/llama-3.3-70b","name":"Llama 3.3 70B"}]}"#;
        let parsed: OpenAiModelsListNamed = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.data.len(), 1);
        assert_eq!(parsed.data[0].id, "meta-llama/llama-3.3-70b");
        assert_eq!(parsed.data[0].name.as_deref(), Some("Llama 3.3 70B"));
    }

    #[test]
    fn parse_mistral_models_list_filters_non_chat() {
        let json = r#"{
            "object": "list",
            "data": [
                {
                    "id": "mistral-large-latest",
                    "capabilities": {
                        "completion_chat": true,
                        "vision": false,
                        "function_calling": true
                    }
                },
                {
                    "id": "pixtral-large-latest",
                    "capabilities": {
                        "completion_chat": true,
                        "vision": true,
                        "function_calling": true
                    }
                },
                {
                    "id": "mistral-embed",
                    "capabilities": {
                        "completion_chat": false,
                        "vision": false,
                        "function_calling": false
                    }
                }
            ]
        }"#;
        let models = parse_mistral_models_list(json).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "mistral-large-latest");
        assert!(!models[0].capabilities.as_ref().is_some_and(|c| c.vision));
        assert!(models[0].capabilities.as_ref().is_some_and(|c| c.tools));
        assert_eq!(models[1].id, "pixtral-large-latest");
        assert!(models[1].capabilities.as_ref().is_some_and(|c| c.vision));
    }

    #[test]
    fn openai_chat_model_filter() {
        assert!(is_openai_chat_model("gpt-4o-mini"));
        assert!(!is_openai_chat_model("text-embedding-3-small"));
    }

    #[test]
    fn groq_vision_model_detection() {
        assert!(is_groq_vision_model(
            "meta-llama/llama-4-scout-17b-16e-instruct"
        ));
        assert!(is_groq_vision_model("qwen/qwen3.8-27b"));
        assert!(!is_groq_vision_model("qwen/qwen3.6-27b"));
        assert!(is_groq_vision_model(
            "meta-llama/llama-4-maverick-17b-128e-instruct"
        ));
        assert!(!is_groq_vision_model("openai/gpt-oss-120b"));
        assert!(!is_groq_vision_model("openai/gpt-oss-20b"));
        assert!(!is_groq_vision_model("groq/compound-mini"));
    }

    #[test]
    fn cerebras_gpt_oss_is_not_vision() {
        assert!(!is_openai_compat_vision_model(
            OpenAiCompatFlavor::Cerebras,
            "gpt-oss-120b"
        ));
    }

    #[test]
    fn cohere_vision_model_detection() {
        assert!(is_openai_compat_vision_model(
            OpenAiCompatFlavor::Cohere,
            "command-a-vision-07-2025"
        ));
        assert!(!is_openai_compat_vision_model(
            OpenAiCompatFlavor::Cohere,
            "command-a"
        ));
    }

    #[test]
    fn xai_vision_model_detection() {
        assert!(is_openai_compat_vision_model(
            OpenAiCompatFlavor::Xai,
            "grok-2-vision-1212"
        ));
        assert!(!is_openai_compat_vision_model(
            OpenAiCompatFlavor::Xai,
            "grok-3"
        ));
    }

    #[test]
    fn moonshot_vision_model_detection() {
        assert!(is_openai_compat_vision_model(
            OpenAiCompatFlavor::Moonshot,
            "moonshot-v1-8k-vision-preview"
        ));
        assert!(!is_openai_compat_vision_model(
            OpenAiCompatFlavor::Moonshot,
            "kimi-k3"
        ));
    }

    #[test]
    fn huggingface_vl_model_detection() {
        assert!(is_openai_compat_vision_model(
            OpenAiCompatFlavor::HuggingFace,
            "Qwen/Qwen2.5-VL-72B-Instruct"
        ));
        assert!(!is_openai_compat_vision_model(
            OpenAiCompatFlavor::HuggingFace,
            "meta-llama/Llama-3.3-70B-Instruct"
        ));
    }

    #[test]
    fn groq_compound_models_do_not_support_local_tools() {
        assert!(!supports_local_tool_calling(
            OpenAiCompatFlavor::Groq,
            "groq/compound-mini"
        ));
        assert!(!supports_local_tool_calling(
            OpenAiCompatFlavor::Groq,
            "groq/compound"
        ));
        assert!(supports_local_tool_calling(
            OpenAiCompatFlavor::Groq,
            "llama-3.3-70b-versatile"
        ));
        assert!(!model_supports_local_tools("groq", "groq/compound-mini"));
        let caps =
            capabilities_for_openai_compat_model(OpenAiCompatFlavor::Groq, "groq/compound-mini");
        assert!(!caps.tools);
    }

    #[test]
    fn model_supports_local_tools_ollama_fallback_when_not_in_catalog() {
        assert!(model_supports_local_tools(
            "ollama",
            "my-local-model:latest"
        ));
    }

    #[test]
    fn groq_scout_capabilities_include_vision() {
        let caps = capabilities_for_openai_compat_model(
            OpenAiCompatFlavor::Groq,
            "meta-llama/llama-4-scout-17b-16e-instruct",
        );
        assert!(caps.vision);
        assert!(caps.tools);
    }

    #[test]
    fn parse_openai_chat_response() {
        let json = r#"{
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "Hello"
                },
                "finish_reason": "stop"
            }]
        }"#;
        let parsed = parse_openai_response("openai", json).unwrap();
        assert_eq!(parsed.message.content, "Hello");
        assert_eq!(parsed.message.role, LlmRole::Assistant);
    }

    #[test]
    fn build_openai_content_with_image() {
        let msg = LlmMessage::user_with_images("chart", vec!["abc".to_string()]);
        let content = build_openai_content(&msg);
        let arr = content.as_array().expect("array");
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["type"], "text");
        assert_eq!(arr[1]["type"], "image_url");
    }
}
