// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

use crate::error::{ApiError, validation_error_message};
use actix_web::{Result as ActixResult, get, post, web::Json};
use open_trading_api::prompts::chat_system_prompt;
use open_trading_exchange::Exchange;
use open_trading_llm::LlmClient;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use validator::Validate;

#[cfg(feature = "swagger-ui")]
use utoipa::ToSchema;

/// Current-value checkbox flags (part 1), flattened into interval config JSON.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct PrecomputeCurrentValueFlagsPart1 {
    #[serde(default, rename = "candlesCurrentValue")]
    pub candles: bool,
    #[serde(default, rename = "macdCurrentValue")]
    pub macd: bool,
    #[serde(default, rename = "rsiCurrentValue")]
    pub rsi: bool,
}

/// Current-value checkbox flags (part 2), flattened into interval config JSON.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct PrecomputeCurrentValueFlagsPart2 {
    #[serde(default, rename = "mfiCurrentValue")]
    pub mfi: bool,
    #[serde(default, rename = "volumeCurrentValue")]
    pub volume: bool,
}

/// Intervals to include per data kind (candles/OHLC and per-indicator). Frontend sends e.g. `["1h","4h","1d"]`.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct PrecomputeIntervalConfigDto {
    #[serde(default)]
    pub candles: Vec<String>,
    #[serde(default)]
    pub macd: Vec<String>,
    #[serde(default)]
    pub rsi: Vec<String>,
    #[serde(default)]
    pub mfi: Vec<String>,
    #[serde(default)]
    pub volume: Vec<String>,
    #[serde(flatten)]
    pub current_value_part1: PrecomputeCurrentValueFlagsPart1,
    #[serde(flatten)]
    pub current_value_part2: PrecomputeCurrentValueFlagsPart2,
}

impl PrecomputeIntervalConfigDto {
    #[must_use]
    pub const fn candles_current_value(&self) -> bool {
        self.current_value_part1.candles
    }

    #[must_use]
    pub const fn macd_current_value(&self) -> bool {
        self.current_value_part1.macd
    }

    #[must_use]
    pub const fn rsi_current_value(&self) -> bool {
        self.current_value_part1.rsi
    }

    #[must_use]
    pub const fn mfi_current_value(&self) -> bool {
        self.current_value_part2.mfi
    }

    #[must_use]
    pub const fn volume_current_value(&self) -> bool {
        self.current_value_part2.volume
    }
}

/// Toggles for performance and trend blocks in precomputed JSON.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct PrecomputeCoreBlockTogglesDto {
    #[serde(default, rename = "includePerformancePanel")]
    pub include_performance_panel: bool,
    #[serde(default, rename = "includeTrends")]
    pub include_trends: bool,
}

/// Toggles for live feed and order book blocks in precomputed JSON.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct PrecomputeFeedBlockTogglesDto {
    #[serde(default, rename = "includeFeedSnapshot")]
    pub include_feed_snapshot: bool,
    #[serde(default, rename = "includeOrderBook")]
    pub include_order_book: bool,
}

/// Toggles for trend, performance, feed, and order book blocks in precomputed JSON.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct PrecomputeBlockTogglesDto {
    #[serde(flatten)]
    pub core: PrecomputeCoreBlockTogglesDto,
    #[serde(flatten)]
    pub feed: PrecomputeFeedBlockTogglesDto,
}

/// Precompute config from frontend: which intervals and blocks to include in precomputed market JSON.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct PrecomputeConfigDto {
    #[serde(default)]
    pub intervals: PrecomputeIntervalConfigDto,
    #[serde(default)]
    pub blocks: PrecomputeBlockTogglesDto,
}

pub use open_trading_llm::DEFAULT_OLLAMA_BASE_URL;

pub const DEFAULT_FINANCE_OLLAMA_MODEL: &str = "qwen3.5:9b";
pub const DEFAULT_VISION_OLLAMA_MODEL: &str = "qwen3-vl:8b-instruct";
pub const DEFAULT_PATTERN_VISION_OLLAMA_MODEL: &str = "qwen3-vl:8b-instruct";
pub const DEFAULT_FINANCE_GEMINI_MODEL: &str = "gemini-3.6-flash";
pub const DEFAULT_VISION_GEMINI_MODEL: &str = "gemini-3.6-flash";
pub const DEFAULT_FINANCE_OPENAI_MODEL: &str = "gpt-4o-mini";
pub const DEFAULT_FINANCE_ANTHROPIC_MODEL: &str = "claude-3-5-haiku-20241022";

fn validate_llm_role(role: &str) -> Result<(), validator::ValidationError> {
    if matches!(role, "user" | "assistant" | "system") {
        Ok(())
    } else {
        Err(
            validator::ValidationError::new("role").with_message(std::borrow::Cow::Borrowed(
                "role must be user, assistant, or system",
            )),
        )
    }
}

pub fn parse_provider(s: &str) -> open_trading_llm::LlmProvider {
    open_trading_llm::normalize_provider_id(s)
}

fn require_known_provider(id: &str, role: &str) -> Result<String, ApiError> {
    let normalized = parse_provider(id);
    if open_trading_llm::is_known_provider_id(&normalized) {
        Ok(normalized)
    } else {
        Err(ApiError::BadRequest(format!(
            "Unknown {role} LLM provider: {normalized}"
        )))
    }
}

/// Per-image metadata from frontend: index, label, origin (in view | from data), and context. Backend logs and uses for strict order; no merging.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ScreenshotImageEntryDto {
    pub index: usize,
    pub label: String,
    pub origin: String,
    #[serde(default)]
    pub timeframe: Option<String>,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub exchange_id: Option<u64>,
    /// Center chart type this screenshot came from (e.g. price, rsi, patternReco). Used to enable specialized vision flows.
    #[serde(default)]
    pub chart_type: Option<String>,
}

/// Visible chart window from the client screenshot (bar offset/count and price range).
#[derive(Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ChartViewportDto {
    #[serde(default)]
    pub bar_offset: Option<u32>,
    #[serde(default)]
    pub bar_count: Option<u32>,
    #[serde(default)]
    pub last_candle_index: Option<u32>,
    #[serde(default)]
    pub price_low: Option<f64>,
    #[serde(default)]
    pub price_high: Option<f64>,
}

#[derive(Clone, Deserialize, Validate)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct LlmChatContext {
    #[serde(default)]
    pub symbol: Option<String>,
    /// Current exchange in UI. Use as default `exchange_id` in market tools; model may still query other exchanges.
    #[serde(default)]
    pub exchange_id: Option<u64>,
    /// Exchange display name from client (e.g. Binance); used when present instead of resolving from `exchange_id`.
    #[serde(default)]
    pub exchange: Option<String>,
    /// Instrument market type from chart selection (e.g. spot, perpetual).
    #[serde(default)]
    pub market_type: Option<String>,
    #[serde(default)]
    pub screenshot_images: Option<Vec<String>>,
    /// Number of images sent by client; backend reconciles with `screenshot_images.len()`.
    #[serde(default)]
    pub image_count: Option<u32>,
    /// Per-image metadata: index, label, origin (in view | from data), timeframe, symbol, `exchange_id`. Labels used for vision; order strict.
    #[serde(default)]
    pub screenshot_image_entries: Option<Vec<ScreenshotImageEntryDto>>,
    /// When true, client requests a trading plan in the response.
    #[serde(default)]
    pub request_plan: Option<bool>,
    /// When true, client requests explicit pattern-recognition run for this turn.
    #[serde(default)]
    pub request_pattern_reco: Option<bool>,
    /// When true, client requests AI-illustrated goal3 chart card for this turn.
    #[serde(default)]
    pub request_pattern_illustration: Option<bool>,
    /// Chart timeframe string from client (e.g. 1D, 60).
    #[serde(default)]
    pub timeframe: Option<String>,
    /// User sentiment hint from client (e.g. bullish, bearish).
    #[serde(default)]
    pub user_sentiment: Option<String>,
    /// Finance LLM provider when set; else falls back to top-level chat `provider`.
    #[serde(default)]
    pub finance_provider: Option<String>,
    /// Finance model name when set; else env per finance provider.
    #[serde(default)]
    pub finance_model: Option<String>,
    /// Vision LLM provider when set; else falls back to top-level chat `provider`.
    #[serde(default)]
    pub vision_provider: Option<String>,
    /// Vision model name when screenshots are attached; used to produce a text summary for reasoning and finance.
    #[serde(default)]
    pub vision_model: Option<String>,
    /// Illustration model for pattern chart image edit when `request_pattern_illustration` is true.
    #[serde(default)]
    pub illustration_model: Option<String>,
    /// When set, precomputed market JSON is filtered to these intervals and blocks; backend always adds current timeframe.
    #[serde(default)]
    pub precompute_config: Option<PrecomputeConfigDto>,
    /// Visible chart viewport when pattern reco screenshots are captured (bar indices + price range).
    #[serde(default)]
    pub chart_viewport: Option<ChartViewportDto>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct LlmChatRequest {
    /// When using conversation mode, backend fetches windowed history from DB; can be empty.
    #[serde(default)]
    messages: Vec<LlmMessageRequest>,
    #[serde(default)]
    pub context: Option<LlmChatContext>,
    /// Optional provider: "ollama", "openai", "anthropic". Defaults to "ollama".
    #[serde(default)]
    pub provider: Option<String>,
    /// Chat model name (e.g. Ollama model name).
    pub model: String,
    /// When set with `message`, backend loads history from DB and appends the new message.
    #[serde(default)]
    pub conversation_id: Option<i64>,
    /// New user message when using conversation mode; must be non-empty if `conversation_id` is set.
    #[serde(default)]
    pub message: Option<String>,
    /// Optional per-request API keys and Ollama URL from client Settings (not persisted server-side).
    #[serde(default)]
    pub credentials: Option<LlmRequestCredentials>,
}

/// Optional custom OpenAI-compatible endpoint credentials.
#[derive(Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct CustomProviderCredentials {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
}

/// Client-supplied credentials; resolved with env fallback in `build_messages_and_router`.
#[derive(Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct LlmRequestCredentials {
    #[serde(default)]
    pub openai_api_key: Option<String>,
    #[serde(default)]
    pub anthropic_api_key: Option<String>,
    #[serde(default)]
    pub ollama_base_url: Option<String>,
    #[serde(default)]
    pub provider_keys: Option<HashMap<String, String>>,
    #[serde(default)]
    pub custom: Option<CustomProviderCredentials>,
}

/// Where a resolved credential came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum CredentialSource {
    Request,
    Env,
    Default,
    None,
}

fn non_empty_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(ToString::to_string)
}

/// Resolves `OpenAI` API key: request credentials, then env.
#[must_use]
pub fn resolve_openai_api_key(
    creds: Option<&LlmRequestCredentials>,
) -> (Option<String>, CredentialSource) {
    if let Some(key) = non_empty_opt(creds.and_then(|c| c.openai_api_key.as_deref())) {
        return (Some(key), CredentialSource::Request);
    }
    if let Ok(key) = std::env::var("OPENAI_API_KEY")
        && let Some(key) = non_empty_opt(Some(key.as_str()))
    {
        return (Some(key), CredentialSource::Env);
    }
    (None, CredentialSource::None)
}

/// Resolves Anthropic API key: request credentials, then env.
#[must_use]
pub fn resolve_anthropic_api_key(
    creds: Option<&LlmRequestCredentials>,
) -> (Option<String>, CredentialSource) {
    if let Some(key) = non_empty_opt(creds.and_then(|c| c.anthropic_api_key.as_deref())) {
        return (Some(key), CredentialSource::Request);
    }
    if let Ok(key) = std::env::var("ANTHROPIC_API_KEY")
        && let Some(key) = non_empty_opt(Some(key.as_str()))
    {
        return (Some(key), CredentialSource::Env);
    }
    (None, CredentialSource::None)
}

/// Resolves Ollama base URL: request credentials, then env, then default.
#[must_use]
pub fn resolve_ollama_base_url(
    creds: Option<&LlmRequestCredentials>,
) -> (String, CredentialSource) {
    if let Some(url) = non_empty_opt(creds.and_then(|c| c.ollama_base_url.as_deref())) {
        return (url, CredentialSource::Request);
    }
    if let Ok(url) = std::env::var("OLLAMA_BASE_URL")
        && let Some(url) = non_empty_opt(Some(url.as_str()))
    {
        return (url, CredentialSource::Env);
    }
    (
        DEFAULT_OLLAMA_BASE_URL.to_string(),
        CredentialSource::Default,
    )
}

/// Converts API credentials into router build input.
#[must_use]
pub fn to_router_credentials(
    creds: Option<&LlmRequestCredentials>,
) -> open_trading_llm::RouterCredentials {
    let (ollama_url, _) = resolve_ollama_base_url(creds);
    let (openai_key, _) = resolve_openai_api_key(creds);
    let (anthropic_key, _) = resolve_anthropic_api_key(creds);
    let provider_keys = creds
        .and_then(|c| c.provider_keys.clone())
        .unwrap_or_default();
    let custom = creds.and_then(|c| c.custom.as_ref());
    open_trading_llm::RouterCredentials {
        ollama_base_url: ollama_url,
        openai_api_key: openai_key,
        anthropic_api_key: anthropic_key,
        provider_keys,
        custom_base_url: custom.and_then(|c| c.base_url.clone()),
        custom_api_key: custom.and_then(|c| c.api_key.clone()),
    }
}

/// Builds an `LlmRouter` from optional request credentials and env fallbacks.
pub fn build_llm_router(creds: Option<&LlmRequestCredentials>) -> open_trading_llm::LlmRouter {
    let router_creds = to_router_credentials(creds);
    open_trading_llm::build_router(&router_creds, "ollama")
}

/// Returns a short preview of request JSON with credential fields redacted.
#[must_use]
pub fn redact_credentials_json_preview(raw: &str) -> String {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return "[unparseable]".to_string();
    };
    if let Some(obj) = value.as_object_mut()
        && let Some(creds) = obj.get_mut("credentials")
    {
        *creds = serde_json::json!({
            "openai_api_key": "[redacted]",
            "anthropic_api_key": "[redacted]",
            "ollama_base_url": creds.get("ollama_base_url").and_then(|v| v.as_str()).map(|s| if s.is_empty() { "" } else { "[set]" }),
            "provider_keys": "[redacted]",
            "custom": "[redacted]",
        });
    }
    let preview = serde_json::to_string(&value).unwrap_or_else(|_| raw.to_string());
    preview.chars().take(200).collect()
}

impl LlmChatRequest {
    /// Number of messages in the request (after rewrite in conversation mode).
    #[must_use]
    pub const fn messages_count(&self) -> usize {
        self.messages.len()
    }

    /// Last user message text from the request, before pipeline enrichment.
    #[must_use]
    pub fn last_user_message_text(&self) -> Option<&str> {
        self.messages
            .iter()
            .rev()
            .find(|m| m.role.eq_ignore_ascii_case("user"))
            .map(|m| m.content.as_str())
            .filter(|s| !s.trim().is_empty())
    }

    /// Builds a request with the given messages and no conversation mode (for synthetic requests).
    #[must_use]
    pub const fn with_messages(
        messages: Vec<LlmMessageRequest>,
        context: Option<LlmChatContext>,
        provider: Option<String>,
        model: String,
        credentials: Option<LlmRequestCredentials>,
    ) -> Self {
        Self {
            messages,
            context,
            provider,
            model,
            conversation_id: None,
            message: None,
            credentials,
        }
    }
}

impl validator::Validate for LlmChatRequest {
    fn validate(&self) -> std::result::Result<(), validator::ValidationErrors> {
        let mut errors = validator::ValidationErrors::new();
        if self.conversation_id.is_some() {
            let msg = self.message.as_deref().unwrap_or("").trim();
            if msg.is_empty() {
                errors.add(
                    "message",
                    validator::ValidationError::new("conversation_mode").with_message(
                        std::borrow::Cow::Borrowed(
                            "message must be non-empty when conversation_id is set",
                        ),
                    ),
                );
            }
        } else if self.messages.is_empty() {
            errors.add(
                "messages",
                validator::ValidationError::new("length").with_message(std::borrow::Cow::Borrowed(
                    "messages must be non-empty when not using conversation_id",
                )),
            );
        } else {
            for m in &self.messages {
                if let Err(e) = m.validate() {
                    errors.merge_self("messages", Err(e));
                    break;
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[derive(Deserialize, Serialize, Validate)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct LlmMessageRequest {
    #[validate(custom(function = "validate_llm_role"))]
    role: String,
    #[validate(length(min = 1, max = 200_000))]
    content: String,
}

impl LlmMessageRequest {
    /// Builds a message for programmatic use (e.g. from DB window).
    #[must_use]
    pub fn new(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
        }
    }
}

/// Resolved LLM provider and model for each chat pipeline role.
#[derive(Clone, Debug)]
pub struct LlmRoleRouting<'a> {
    pub chat_provider: open_trading_llm::LlmProvider,
    pub finance_provider: open_trading_llm::LlmProvider,
    pub vision_provider: open_trading_llm::LlmProvider,
    pub chat_model: &'a str,
    pub finance_model: String,
    pub vision_model: String,
}

/// Result of building messages and router from a chat request.
pub type BuildMessagesAndRouterResult<'a> = Result<
    (
        Vec<open_trading_llm::LlmMessage>,
        open_trading_llm::LlmRouter,
        LlmRoleRouting<'a>,
    ),
    ApiError,
>;

fn resolve_role_provider(role_provider: Option<&str>, chat_provider: &str) -> String {
    if let Some(provider) = role_provider {
        let trimmed = provider.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    chat_provider.to_string()
}

fn resolve_finance_provider(ctx: Option<&LlmChatContext>, chat_provider: &str) -> String {
    resolve_role_provider(
        ctx.and_then(|c| c.finance_provider.as_deref()),
        chat_provider,
    )
}

/// Resolves vision provider: context override else chat provider.
pub fn resolve_vision_provider(ctx: Option<&LlmChatContext>, chat_provider: &str) -> String {
    resolve_role_provider(
        ctx.and_then(|c| c.vision_provider.as_deref()),
        chat_provider,
    )
}

/// Resolves the finance model: context value if non-empty, else env per provider.
pub fn resolve_finance_model(provider: &str, from_context: Option<&str>) -> String {
    if let Some(s) = from_context {
        let s = s.trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    let env_key = format!(
        "FINANCE_{}_MODEL",
        provider.to_uppercase().replace('-', "_")
    );
    if let Ok(model) = std::env::var(&env_key) {
        let trimmed = model.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    match provider {
        "ollama" => std::env::var("FINANCE_OLLAMA_MODEL")
            .unwrap_or_else(|_| DEFAULT_FINANCE_OLLAMA_MODEL.to_string()),
        "gemini" => std::env::var("FINANCE_GEMINI_MODEL")
            .unwrap_or_else(|_| DEFAULT_FINANCE_GEMINI_MODEL.to_string()),
        "openai" => std::env::var("FINANCE_OPENAI_MODEL")
            .unwrap_or_else(|_| DEFAULT_FINANCE_OPENAI_MODEL.to_string()),
        "anthropic" => std::env::var("FINANCE_ANTHROPIC_MODEL")
            .unwrap_or_else(|_| DEFAULT_FINANCE_ANTHROPIC_MODEL.to_string()),
        _ => String::new(),
    }
}

/// Resolves the vision model: context value if non-empty, else env per provider.
pub fn resolve_vision_model(provider: &str, from_context: Option<&str>) -> String {
    if let Some(s) = from_context {
        let s = s.trim();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    let env_key = format!("VISION_{}_MODEL", provider.to_uppercase().replace('-', "_"));
    if let Ok(model) = std::env::var(&env_key) {
        let trimmed = model.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    match provider {
        "ollama" => std::env::var("VISION_OLLAMA_MODEL")
            .unwrap_or_else(|_| DEFAULT_VISION_OLLAMA_MODEL.to_string()),
        "gemini" => std::env::var("VISION_GEMINI_MODEL")
            .unwrap_or_else(|_| DEFAULT_VISION_GEMINI_MODEL.to_string()),
        "openai" => std::env::var("VISION_OPENAI_MODEL")
            .unwrap_or_else(|_| DEFAULT_FINANCE_OPENAI_MODEL.to_string()),
        "anthropic" => std::env::var("VISION_ANTHROPIC_MODEL")
            .unwrap_or_else(|_| DEFAULT_FINANCE_ANTHROPIC_MODEL.to_string()),
        _ => String::new(),
    }
}

/// Resolves the model for pattern-recognition vision (Ollama thinking VL tags map to instruct).
#[must_use]
pub fn resolve_pattern_vision_model(provider: &str, vision_model: &str) -> String {
    if let Ok(override_model) = std::env::var("PATTERN_VISION_OLLAMA_MODEL") {
        let trimmed = override_model.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if provider != "ollama" {
        return vision_model.to_string();
    }
    let model = vision_model.trim();
    match model {
        "qwen3-vl:8b" | "qwen3-vl:8b-thinking" => DEFAULT_PATTERN_VISION_OLLAMA_MODEL.to_string(),
        "qwen3-vl:2b" | "qwen3-vl:2b-thinking" => "qwen3-vl:2b-instruct".to_string(),
        other if other.ends_with("-thinking") => {
            format!("{}-instruct", other.trim_end_matches("-thinking"))
        }
        other => other.to_string(),
    }
}

/// Resolves the illustration model: context value if non-empty, else server default.
#[must_use]
pub fn resolve_illustration_model_for_request(from_context: Option<&str>) -> String {
    open_trading_llm::resolve_illustration_model(from_context)
}

/// Returns global illustration service config when the server is configured.
#[must_use]
pub fn resolve_global_illustration_service() -> Option<open_trading_llm::GlobalIllustrationConfig> {
    open_trading_llm::resolve_global_illustration_config()
}

fn illustration_service_status() -> IllustrationServiceStatus {
    match open_trading_llm::resolve_global_illustration_config() {
        Some(cfg) => IllustrationServiceStatus {
            available: true,
            model: Some(cfg.model),
            label: Some(cfg.label),
            backend: Some(cfg.backend_id),
        },
        None => IllustrationServiceStatus {
            available: false,
            model: None,
            label: None,
            backend: None,
        },
    }
}

fn context_prefix_parts(ctx: &LlmChatContext) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(ref sym) = ctx.symbol {
        let s = sym.trim();
        if !s.is_empty() {
            parts.push(format!("Symbol: {s}"));
        }
    }
    if let Some(eid) = ctx.exchange_id {
        let label = ctx
            .exchange
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(
                || {
                    Exchange::from_id(eid)
                        .map_or_else(|| eid.to_string(), |e| e.label().to_string())
                },
                String::from,
            );
        parts.push(format!(
            "Exchange: {label} (exchange_id = {eid}). Use this as the default exchange_id for market_by_symbol/market_ohlc unless the user asks for another exchange."
        ));
    }
    if let Some(ref mt) = ctx.market_type {
        let m = mt.trim();
        if !m.is_empty() {
            parts.push(format!(
                "Market type: {m}. Use this as the default market_type for market_by_symbol/market_ohlc unless the user asks for another market type."
            ));
        }
    }
    if let Some(ref tf) = ctx.timeframe {
        let t = tf.trim();
        if !t.is_empty() {
            parts.push(format!("Timeframe: {t}"));
        }
    }
    let sentiment = match ctx.user_sentiment.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() && s.eq_ignore_ascii_case("bullish") => "bullish",
        Some(s) if !s.is_empty() && s.eq_ignore_ascii_case("bearish") => "bearish",
        _ => "neutral",
    };
    parts.push(format!("User sentiment: {sentiment}"));
    parts
}

fn apply_context_to_last_user_message(
    messages: &mut [open_trading_llm::LlmMessage],
    ctx: &LlmChatContext,
) {
    let Some(last) = messages.last_mut() else {
        return;
    };
    if !matches!(last.role, open_trading_llm::LlmRole::User) {
        return;
    }
    let prefix_parts = context_prefix_parts(ctx);
    if !prefix_parts.is_empty() {
        let mut prefix = String::from("Context:\n");
        prefix.push_str(&prefix_parts.join("\n"));
        prefix.push_str(
            "\n\nUser question (focus your analysis on answering this, using the context and any precomputed market data and indicator sections in the prompt):\n",
        );
        last.content.insert_str(0, &prefix);
    }
    if let Some(ref imgs) = ctx.screenshot_images
        && !imgs.is_empty()
    {
        last.images = Some(open_trading_llm::LlmMessageImages {
            base64: imgs.clone(),
        });
    }
}

/// Builds `LlmMessage` list and `LlmRouter` from a chat request.
pub fn build_messages_and_router(req: &LlmChatRequest) -> BuildMessagesAndRouterResult<'_> {
    req.validate()
        .map_err(|e| ApiError::BadRequest(validation_error_message(&e)))?;
    for m in &req.messages {
        m.validate()
            .map_err(|e| ApiError::BadRequest(validation_error_message(&e)))?;
    }
    let mut messages: Vec<open_trading_llm::LlmMessage> = req
        .messages
        .iter()
        .map(|m| match m.role.as_str() {
            "system" => open_trading_llm::LlmMessage::system(m.content.clone()),
            "assistant" => open_trading_llm::LlmMessage::assistant(m.content.clone()),
            _ => open_trading_llm::LlmMessage::user(m.content.clone()),
        })
        .collect();
    if let Some(ref ctx) = req.context {
        apply_context_to_last_user_message(&mut messages, ctx);
    }

    // Prepend chat system prompt, then keep the last user message (with images).
    let mut out_messages: Vec<open_trading_llm::LlmMessage> =
        vec![open_trading_llm::LlmMessage::system(chat_system_prompt())];
    if let Some(last_user) = messages
        .iter()
        .rev()
        .find(|m| matches!(m.role, open_trading_llm::LlmRole::User))
    {
        out_messages.push(last_user.clone());
    }
    let messages = out_messages;

    let chat_provider_id =
        require_known_provider(req.provider.as_deref().unwrap_or("ollama"), "chat")?;
    let chat_provider = parse_provider(&chat_provider_id);
    let finance_provider_id = require_known_provider(
        &resolve_finance_provider(req.context.as_ref(), &chat_provider_id),
        "finance",
    )?;
    let finance_provider = parse_provider(&finance_provider_id);
    let vision_provider_id = require_known_provider(
        &resolve_vision_provider(req.context.as_ref(), &chat_provider_id),
        "vision",
    )?;
    let vision_provider = parse_provider(&vision_provider_id);
    let chat_model = req.model.as_str();
    if chat_model.trim().is_empty() {
        return Err(ApiError::BadRequest(
            "Select a chat model from the provider list.".to_string(),
        ));
    }
    let vision_model = resolve_vision_model(
        &vision_provider_id,
        req.context.as_ref().and_then(|c| c.vision_model.as_deref()),
    );
    if let Some(ctx) = req.context.as_ref() {
        let has_images = ctx
            .screenshot_images
            .as_ref()
            .is_some_and(|images| !images.is_empty());
        if has_images && vision_model.trim().is_empty() {
            return Err(ApiError::BadRequest(
                "Select a vision model before sending screenshots.".to_string(),
            ));
        }
    }
    let finance_model = resolve_finance_model(
        &finance_provider_id,
        req.context
            .as_ref()
            .and_then(|c| c.finance_model.as_deref()),
    );

    let router = build_llm_router(req.credentials.as_ref());
    Ok((
        messages,
        router,
        LlmRoleRouting {
            chat_provider,
            finance_provider,
            vision_provider,
            chat_model,
            finance_model,
            vision_model,
        },
    ))
}

#[derive(Deserialize)]
struct OllamaTagsModel {
    name: String,
}

#[derive(Deserialize)]
struct OllamaTagsResponse {
    models: Vec<OllamaTagsModel>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct OllamaModelsResponse {
    pub models: Vec<String>,
}

/// Lists Ollama model names from the configured `OLLAMA_BASE_URL` (GET /api/tags).
#[utoipa::path(
    get,
    path = "/llm/ollama/models",
    tag = "LLM",
    responses((status = 200, description = "List of Ollama model names", body = OllamaModelsResponse))
)]
#[get("/llm/ollama/models")]
pub async fn llm_ollama_models() -> ActixResult<Json<OllamaModelsResponse>, ApiError> {
    let (base_url, _) = resolve_ollama_base_url(None);
    let base_url = base_url.trim_end_matches('/');
    let url = format!("{base_url}/api/tags");
    let client = reqwest::Client::new();
    let res = client
        .get(&url)
        .send()
        .await
        .map_err(|e| ApiError::Llm(open_trading_llm::LlmError::Request(e)))?;
    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(ApiError::BadRequest(format!(
            "Ollama tags request failed: {status} {body}"
        )));
    }
    let body = res
        .text()
        .await
        .map_err(|e| ApiError::Llm(open_trading_llm::LlmError::Request(e)))?;
    let parsed: OllamaTagsResponse = serde_json::from_str(&body)
        .map_err(|e| ApiError::BadRequest(format!("Invalid Ollama tags response: {e}")))?;
    let mut names: Vec<String> = parsed.models.into_iter().map(|m| m.name).collect();
    names.sort();
    Ok(Json(OllamaModelsResponse { models: names }))
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ProviderStatusEntry {
    pub id: String,
    pub available: bool,
    pub source: CredentialSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct IllustrationServiceStatus {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ProvidersResponse {
    pub providers: Vec<ProviderStatusEntry>,
    pub illustration: IllustrationServiceStatus,
}

#[derive(Clone, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ProvidersQueryBody {
    #[serde(default)]
    pub credentials: Option<LlmRequestCredentials>,
}

fn provider_entry(
    id: &str,
    available: bool,
    source: CredentialSource,
    hint: Option<&str>,
) -> ProviderStatusEntry {
    ProviderStatusEntry {
        id: id.to_string(),
        available,
        source,
        hint: hint.map(ToString::to_string),
    }
}

async fn ollama_reachable(base_url: &str) -> bool {
    let url = format!("{}/api/tags", base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    client
        .get(&url)
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

fn ollama_test_model() -> String {
    std::env::var("OLLAMA_TEST_MODEL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::env::var("OLLAMA_MODEL").ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "llama3.2:3b".to_string())
}

async fn ollama_verify_inference(base_url: &str) -> Result<(), String> {
    if !ollama_reachable(base_url).await {
        return Err("Ollama not reachable at configured URL".to_string());
    }
    let model = ollama_test_model();
    let client = open_trading_llm::OllamaClient::new(base_url);
    let messages = [open_trading_llm::LlmMessage::user("ping")];
    let probe_secs = std::env::var("OLLAMA_TEST_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let probe_timeout = std::time::Duration::from_secs(probe_secs.max(15));
    match tokio::time::timeout(probe_timeout, client.chat(&messages, None, &model)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.user_message()),
        Err(_) => Err(format!(
            "Ollama did not answer within {}s (test model: {model}). The Ollama daemon may be stuck — restart it (`ollama serve`) or pick another model.",
            probe_timeout.as_secs()
        )),
    }
}

fn build_providers_status(creds: Option<&LlmRequestCredentials>) -> ProvidersResponse {
    let router_creds = to_router_credentials(creds);
    let mut providers = Vec::new();

    for spec in open_trading_llm::PROVIDER_CATALOG {
        if spec.id == "custom" {
            let available = open_trading_llm::provider_has_credentials("custom", &router_creds);
            providers.push(provider_entry(
                spec.id,
                available,
                if available {
                    CredentialSource::Request
                } else {
                    CredentialSource::None
                },
                if available {
                    None
                } else {
                    Some("Set base URL and API key in LLM Settings")
                },
            ));
            continue;
        }

        let available = open_trading_llm::provider_has_credentials(spec.id, &router_creds);
        let (source, hint) = credential_source_for_provider(spec.id, available, creds);
        providers.push(provider_entry(spec.id, available, source, hint));
    }

    ProvidersResponse {
        providers,
        illustration: illustration_service_status(),
    }
}

fn credential_source_for_provider(
    provider_id: &str,
    available: bool,
    creds: Option<&LlmRequestCredentials>,
) -> (CredentialSource, Option<&'static str>) {
    if !available {
        return (CredentialSource::None, Some("Add API key in LLM Settings"));
    }
    if let Some(c) = creds {
        if provider_id == "ollama" {
            if c.ollama_base_url
                .as_ref()
                .is_some_and(|u| !u.trim().is_empty())
            {
                return (CredentialSource::Request, None);
            }
        } else if provider_id == "openai" {
            if c.openai_api_key
                .as_ref()
                .is_some_and(|k| !k.trim().is_empty())
            {
                return (CredentialSource::Request, None);
            }
        } else if provider_id == "anthropic" {
            if c.anthropic_api_key
                .as_ref()
                .is_some_and(|k| !k.trim().is_empty())
            {
                return (CredentialSource::Request, None);
            }
        } else if c
            .provider_keys
            .as_ref()
            .and_then(|m| m.get(provider_id))
            .is_some_and(|k| !k.trim().is_empty())
        {
            return (CredentialSource::Request, None);
        }
    }
    if provider_id == "ollama" {
        let (_, source) = resolve_ollama_base_url(creds);
        return (source, None);
    }
    (CredentialSource::Env, None)
}

/// Reports which LLM providers are configured (env and/or optional request credentials).
#[utoipa::path(
    get,
    path = "/llm/providers",
    tag = "LLM",
    responses((status = 200, description = "Provider availability", body = ProvidersResponse))
)]
#[get("/llm/providers")]
pub async fn llm_providers() -> ActixResult<Json<ProvidersResponse>, ApiError> {
    let mut status = build_providers_status(None);
    let (ollama_url, _) = resolve_ollama_base_url(None);
    if !ollama_reachable(&ollama_url).await
        && let Some(entry) = status.providers.iter_mut().find(|p| p.id == "ollama")
    {
        entry.available = false;
        entry.hint = Some("Ollama not reachable at configured URL".to_string());
    }
    Ok(Json(status))
}

/// Reports provider availability using optional client credentials in the request body.
#[post("/llm/providers/status")]
pub async fn llm_providers_with_credentials(
    body: Json<ProvidersQueryBody>,
) -> ActixResult<Json<ProvidersResponse>, ApiError> {
    let mut status = build_providers_status(body.credentials.as_ref());
    let (ollama_url, _) = resolve_ollama_base_url(body.credentials.as_ref());
    if !ollama_reachable(&ollama_url).await
        && let Some(entry) = status.providers.iter_mut().find(|p| p.id == "ollama")
    {
        entry.available = false;
        entry.hint = Some("Ollama not reachable at configured URL".to_string());
    }
    Ok(Json(status))
}

#[derive(Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ProviderTestRequest {
    pub provider: String,
    #[serde(default)]
    pub credentials: Option<LlmRequestCredentials>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ProviderTestResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Tests connectivity for a provider using resolved credentials.
#[post("/llm/providers/test")]
pub async fn llm_providers_test(
    body: Json<ProviderTestRequest>,
) -> ActixResult<Json<ProviderTestResponse>, ApiError> {
    let provider_id = parse_provider(&body.provider);
    let creds = body.credentials.as_ref();
    let router = build_llm_router(creds);
    let result = if provider_id == "ollama" {
        let (url, _) = resolve_ollama_base_url(creds);
        ollama_verify_inference(&url).await
    } else if let Some(client) = router.client(&provider_id) {
        client
            .list_models()
            .await
            .map(|_| ())
            .map_err(|e| e.user_message())
    } else {
        Err(format!(
            "Provider {provider_id} not configured. Add API key in LLM Settings."
        ))
    };
    match result {
        Ok(()) => Ok(Json(ProviderTestResponse {
            ok: true,
            error: None,
        })),
        Err(msg) => Ok(Json(ProviderTestResponse {
            ok: false,
            error: Some(msg),
        })),
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ModelCapabilitiesDto {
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

#[derive(Clone, Serialize, Default)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ModelRecommendationDto {
    pub finance: bool,
    pub chat: bool,
    pub vision: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub enum ModelBillingDto {
    Free,
    Paid,
}

#[derive(Clone, Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct LlmModelEntryDto {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ModelCapabilitiesDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    pub recommended: ModelRecommendationDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub billing: Option<ModelBillingDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_limit_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_summary: Option<String>,
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct CloudModelsResponse {
    pub models: Vec<LlmModelEntryDto>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

const fn to_model_billing_dto(billing: open_trading_llm::ModelBilling) -> ModelBillingDto {
    match billing {
        open_trading_llm::ModelBilling::Free => ModelBillingDto::Free,
        open_trading_llm::ModelBilling::Paid => ModelBillingDto::Paid,
    }
}

fn to_model_dtos(
    provider_id: &str,
    models: Vec<open_trading_llm::LlmModelEntry>,
) -> Vec<LlmModelEntryDto> {
    models
        .into_iter()
        .map(|m| {
            let flags = open_trading_llm::recommendation_flags(provider_id, &m.id);
            let billing = open_trading_llm::resolve_model_billing(provider_id, &m.id, m.billing)
                .map(to_model_billing_dto);
            let quota_summary = open_trading_llm::quota_summary_for_model(provider_id, &m);
            LlmModelEntryDto {
                id: m.id,
                label: m.label,
                capabilities: m.capabilities.map(|c| ModelCapabilitiesDto {
                    chat: c.chat,
                    vision: c.vision,
                    tools: c.tools,
                }),
                max_input_tokens: m.max_input_tokens,
                max_output_tokens: m.max_output_tokens,
                recommended: ModelRecommendationDto {
                    finance: flags.finance,
                    chat: flags.chat,
                    vision: flags.vision,
                },
                billing,
                rate_limit_tier: m.rate_limit_tier,
                quota_summary,
            }
        })
        .collect()
}

fn finalize_api_models(
    provider_id: &str,
    api_models: Vec<open_trading_llm::LlmModelEntry>,
) -> Vec<LlmModelEntryDto> {
    let mut models = to_model_dtos(provider_id, api_models);
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models
}

fn models_api_response(
    provider_id: &str,
    api_models: Vec<open_trading_llm::LlmModelEntry>,
) -> CloudModelsResponse {
    let raw_count = api_models.len();
    let models = finalize_api_models(provider_id, api_models);
    tracing::info!(
        provider = provider_id,
        raw_count,
        count = models.len(),
        "llm provider model list loaded"
    );
    CloudModelsResponse {
        models,
        source: "api".to_string(),
        error: None,
    }
}

fn models_error_response(provider_id: &str, reason: impl Into<String>) -> CloudModelsResponse {
    let reason = reason.into();
    tracing::warn!(
        provider = provider_id,
        reason = %reason,
        "llm provider model list failed"
    );
    CloudModelsResponse {
        models: Vec::new(),
        source: "error".to_string(),
        error: Some(reason),
    }
}

/// Lists `OpenAI` chat models using resolved credentials (client body or env).
#[post("/llm/openai/models")]
pub async fn llm_openai_models(
    body: Json<ProvidersQueryBody>,
) -> ActixResult<Json<CloudModelsResponse>, ApiError> {
    llm_provider_models_impl("openai", body).await
}

/// Lists Anthropic models using resolved credentials (client body or env).
#[post("/llm/anthropic/models")]
pub async fn llm_anthropic_models(
    body: Json<ProvidersQueryBody>,
) -> ActixResult<Json<CloudModelsResponse>, ApiError> {
    llm_provider_models_impl("anthropic", body).await
}

#[derive(Deserialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ProviderModelsPath {
    provider: String,
}

/// Lists models for any catalog provider using resolved credentials.
#[post("/llm/{provider}/models")]
pub async fn llm_provider_models(
    path: actix_web::web::Path<ProviderModelsPath>,
    body: Json<ProvidersQueryBody>,
) -> ActixResult<Json<CloudModelsResponse>, ApiError> {
    let provider_id = parse_provider(&path.provider);
    llm_provider_models_impl(&provider_id, body).await
}

async fn llm_provider_models_impl(
    provider_id: &str,
    body: Json<ProvidersQueryBody>,
) -> ActixResult<Json<CloudModelsResponse>, ApiError> {
    if provider_id == "ollama" {
        let router = build_llm_router(body.credentials.as_ref());
        if let Some(client) = router.client("ollama") {
            return Ok(Json(client.list_models().await.map_or_else(
                |e| models_error_response(provider_id, e.user_message()),
                |models| models_api_response(provider_id, models),
            )));
        }
        return Ok(Json(models_error_response(
            provider_id,
            "Ollama client not configured",
        )));
    }

    if provider_id == "openrouter" {
        let router = build_llm_router(body.credentials.as_ref());
        if let Some(client) = router.client("openrouter") {
            return Ok(Json(client.list_models().await.map_or_else(
                |e| models_error_response(provider_id, e.user_message()),
                |models| models_api_response(provider_id, models),
            )));
        }
        return Ok(Json(
            open_trading_llm::list_public_openrouter_models()
                .await
                .map_or_else(
                    |e| models_error_response(provider_id, e.user_message()),
                    |models| models_api_response(provider_id, models),
                ),
        ));
    }

    let router = build_llm_router(body.credentials.as_ref());
    let Some(client) = router.client(provider_id) else {
        return Ok(Json(models_error_response(
            provider_id,
            format!(
                "Provider {provider_id} is not configured. Add an API key in LLM Settings or backend/.env."
            ),
        )));
    };
    Ok(Json(client.list_models().await.map_or_else(
        |e| models_error_response(provider_id, e.user_message()),
        |models| models_api_response(provider_id, models),
    )))
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct CatalogProviderDto {
    pub id: String,
    pub display_name: String,
    pub group: String,
    pub env_api_key: String,
    pub capabilities: CatalogCapabilitiesDto,
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct CatalogModesDto {
    pub chat: bool,
    pub stream: bool,
    pub vision: bool,
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct CatalogCapabilitiesDto {
    #[serde(flatten)]
    pub modes: CatalogModesDto,
    pub tools: bool,
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct ProvidersCatalogResponse {
    pub providers: Vec<CatalogProviderDto>,
}

/// Returns the static provider catalog (no secrets).
#[get("/llm/providers/catalog")]
pub async fn llm_providers_catalog() -> ActixResult<Json<ProvidersCatalogResponse>, ApiError> {
    let providers = open_trading_llm::PROVIDER_CATALOG
        .iter()
        .map(|spec| CatalogProviderDto {
            id: spec.id.to_string(),
            display_name: spec.display_name.to_string(),
            group: spec.group.to_string(),
            env_api_key: spec.env_api_key.to_string(),
            capabilities: CatalogCapabilitiesDto {
                modes: CatalogModesDto {
                    chat: spec.capabilities.modes.chat,
                    stream: spec.capabilities.modes.stream,
                    vision: spec.capabilities.modes.vision,
                },
                tools: spec.capabilities.tools,
            },
        })
        .collect();
    Ok(Json(ProvidersCatalogResponse { providers }))
}

#[derive(Serialize)]
#[cfg_attr(feature = "swagger-ui", derive(ToSchema))]
pub struct IllustrationStatusResponse {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
}

/// Returns server-wide pattern illustration availability (NVIDIA / `OpenAI` / custom env).
#[get("/llm/illustration/status")]
pub async fn llm_illustration_status() -> ActixResult<Json<IllustrationStatusResponse>, ApiError> {
    let status = illustration_service_status();
    Ok(Json(IllustrationStatusResponse {
        available: status.available,
        model: status.model,
        label: status.label,
        backend: status.backend,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entries(count: usize) -> Vec<open_trading_llm::LlmModelEntry> {
        (0..count)
            .map(|i| {
                open_trading_llm::LlmModelEntry::with_capabilities(
                    format!("model-{i:02}"),
                    format!("Model {i:02}"),
                    None,
                )
            })
            .collect()
    }

    #[test]
    fn model_dto_includes_billing_quota_summary() {
        let entry = open_trading_llm::LlmModelEntry {
            id: "z-ai/glm-5.2:free".into(),
            label: "GLM 5.2".into(),
            capabilities: None,
            max_input_tokens: None,
            max_output_tokens: None,
            billing: Some(open_trading_llm::ModelBilling::Free),
            rate_limit_tier: None,
        };
        let dtos = to_model_dtos("openrouter", vec![entry]);
        assert_eq!(dtos.len(), 1);
        assert_eq!(dtos[0].quota_summary.as_deref(), Some("Billing: free"));
    }

    #[test]
    fn finalize_api_models_returns_all_entries() {
        let models = finalize_api_models("groq", mk_entries(40));
        assert_eq!(models.len(), 40);
    }

    #[test]
    fn resolve_vision_model_without_context_or_env_is_empty_for_cloud() {
        assert_eq!(resolve_vision_model("groq", None), "");
        assert_eq!(resolve_vision_model("zai", None), "");
        assert_eq!(
            resolve_vision_model("gemini", None),
            DEFAULT_VISION_GEMINI_MODEL
        );
    }

    #[test]
    fn resolve_vision_model_uses_context_when_set() {
        assert_eq!(resolve_vision_model("groq", Some("llava")), "llava");
    }

    #[test]
    fn resolve_finance_model_without_context_or_env_is_empty_for_cloud() {
        assert_eq!(resolve_finance_model("openrouter", None), "");
        assert_eq!(resolve_finance_model("zai", None), "");
        assert_eq!(
            resolve_finance_model("gemini", None),
            DEFAULT_FINANCE_GEMINI_MODEL
        );
    }

    #[test]
    fn resolve_role_provider_falls_back_to_chat_provider() {
        assert_eq!(resolve_role_provider(None, "groq"), "groq");
        assert_eq!(resolve_role_provider(Some(""), "groq"), "groq");
        assert_eq!(resolve_role_provider(Some("  "), "groq"), "groq");
        assert_eq!(resolve_role_provider(Some("ollama"), "groq"), "ollama");
    }

    #[test]
    fn resolve_finance_provider_uses_context_override() {
        let ctx = LlmChatContext {
            symbol: None,
            exchange_id: None,
            exchange: None,
            market_type: None,
            screenshot_images: None,
            image_count: None,
            screenshot_image_entries: None,
            request_plan: None,
            request_pattern_reco: None,
            request_pattern_illustration: None,
            timeframe: None,
            user_sentiment: None,
            finance_provider: Some("ollama".to_string()),
            finance_model: None,
            vision_provider: None,
            vision_model: None,
            illustration_model: None,
            precompute_config: None,
            chart_viewport: None,
        };
        assert_eq!(resolve_finance_provider(Some(&ctx), "groq"), "ollama");
        assert_eq!(resolve_finance_provider(None, "groq"), "groq");
    }

    #[test]
    fn resolve_vision_provider_uses_context_override() {
        let ctx = LlmChatContext {
            symbol: None,
            exchange_id: None,
            exchange: None,
            market_type: None,
            screenshot_images: None,
            image_count: None,
            screenshot_image_entries: None,
            request_plan: None,
            request_pattern_reco: None,
            request_pattern_illustration: None,
            timeframe: None,
            user_sentiment: None,
            finance_provider: None,
            finance_model: None,
            vision_provider: Some("openai".to_string()),
            vision_model: None,
            illustration_model: None,
            precompute_config: None,
            chart_viewport: None,
        };
        assert_eq!(resolve_vision_provider(Some(&ctx), "groq"), "openai");
        assert_eq!(resolve_vision_provider(None, "groq"), "groq");
    }
}
