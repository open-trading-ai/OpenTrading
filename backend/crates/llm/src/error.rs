// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! LLM client errors.

use thiserror::Error;

/// Classified error kind for retry and UI messaging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmErrorKind {
    Auth,
    RateLimit,
    Timeout,
    InvalidModel,
    Provider,
    Network,
    Json,
    ToolProvider,
}

#[derive(Error, Debug)]
pub enum LlmError {
    #[error("HTTP request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Provider error: {0}")]
    Provider(String),
    #[error("Tool provider error: {0}")]
    ToolProvider(String),
}

/// Max characters shown in chat UI and streamed error chunks (provider body is already capped separately).
const USER_VISIBLE_ERROR_MAX_LEN: usize = 500;

impl LlmError {
    #[must_use]
    pub fn kind(&self) -> LlmErrorKind {
        match self {
            Self::Request(e) => {
                if e.is_timeout() {
                    LlmErrorKind::Timeout
                } else if e.is_connect() || e.is_request() {
                    LlmErrorKind::Network
                } else {
                    LlmErrorKind::Provider
                }
            }
            Self::Json(_) => LlmErrorKind::Json,
            Self::ToolProvider(_) => LlmErrorKind::ToolProvider,
            Self::Provider(msg) => classify_provider_message(msg),
        }
    }

    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(
            self.kind(),
            LlmErrorKind::RateLimit | LlmErrorKind::Timeout | LlmErrorKind::Network
        )
    }

    /// Full provider or transport error text for logs and debug files.
    #[must_use]
    pub fn detail_message(&self) -> String {
        match self {
            Self::Provider(msg) | Self::ToolProvider(msg) => msg.clone(),
            Self::Request(err) => err.to_string(),
            Self::Json(err) => format!("Invalid response from provider: {err}"),
        }
    }

    /// Truncated message for chat UI, settings tests, and streamed error chunks.
    #[must_use]
    pub fn user_message(&self) -> String {
        truncate_for_display(&self.detail_message(), USER_VISIBLE_ERROR_MAX_LEN)
    }
}

fn truncate_for_display(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn classify_provider_message(msg: &str) -> LlmErrorKind {
    let lower = msg.to_lowercase();
    if lower.contains("401") || lower.contains("403") || lower.contains("unauthorized") {
        return LlmErrorKind::Auth;
    }
    if lower.contains("429") || lower.contains("rate limit") {
        return LlmErrorKind::RateLimit;
    }
    if lower.contains("timeout") || lower.contains("timed out") || lower.contains("llama-server") {
        return LlmErrorKind::Timeout;
    }
    if lower.contains("404") && lower.contains("model") {
        return LlmErrorKind::InvalidModel;
    }
    if lower.contains("502") || lower.contains("503") || lower.contains("504") {
        return LlmErrorKind::Network;
    }
    LlmErrorKind::Provider
}

const CONTENT_FILTER_USER_MESSAGE: &str =
    "Response blocked by the provider content policy. Try a different model or adjust the request.";

fn provider_body_detail(body: &str) -> String {
    extract_provider_error_message(body).unwrap_or_else(|| body.chars().take(500).collect())
}

/// Extracts a user-facing message from an OpenAI-compatible provider error JSON body.
fn extract_provider_error_message(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = serde_json::from_str::<serde_json::Value>(trimmed).ok()?;
    let error = parsed.get("error")?;
    let code = error
        .get("code")
        .and_then(serde_json::Value::as_str)
        .map(str::to_ascii_lowercase);
    if code.as_deref() == Some("content_filter") {
        return Some(CONTENT_FILTER_USER_MESSAGE.to_string());
    }
    let message = error.get("message").and_then(serde_json::Value::as_str)?;
    if message.trim().is_empty() {
        return None;
    }
    Some(message.trim().to_string())
}

/// Builds a provider HTTP error including status and body snippet.
#[must_use]
pub fn format_provider_http_error(
    provider_id: &str,
    status: reqwest::StatusCode,
    body: &str,
) -> LlmError {
    let detail = provider_body_detail(body);
    LlmError::Provider(format!("{provider_id} {status}: {detail}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryable_rate_limit_and_timeout() {
        assert!(LlmError::Provider("429 rate limit".into()).is_retryable());
        assert!(LlmError::Provider("request timed out".into()).is_retryable());
        assert!(!LlmError::Provider("401 unauthorized".into()).is_retryable());
    }

    #[test]
    fn user_message_truncates_long_detail() {
        let long = "x".repeat(600);
        let err = LlmError::Provider(long);
        assert_eq!(err.detail_message().len(), 600);
        assert_eq!(err.user_message().chars().count(), 501);
        assert!(err.user_message().ends_with('…'));
    }

    #[test]
    fn user_message_returns_provider_body_for_rate_limit() {
        let err = LlmError::Provider("zai 429 Too Many Requests: quota exceeded".into());
        assert_eq!(
            err.user_message(),
            "zai 429 Too Many Requests: quota exceeded"
        );
    }

    #[test]
    fn classifies_auth_and_invalid_model() {
        assert_eq!(
            LlmError::Provider("openai 401: bad key".into()).kind(),
            LlmErrorKind::Auth
        );
        assert_eq!(
            LlmError::Provider("404 model not found".into()).kind(),
            LlmErrorKind::InvalidModel
        );
    }

    #[test]
    fn format_provider_http_error_extracts_openai_message() {
        let body = r#"{"error":{"message":"model not found","type":"invalid_request_error"}}"#;
        let err = format_provider_http_error("groq", reqwest::StatusCode::BAD_REQUEST, body);
        assert_eq!(
            err.detail_message(),
            "groq 400 Bad Request: model not found"
        );
    }

    #[test]
    fn format_provider_http_error_maps_content_filter_to_friendly_message() {
        let body = r#"{"error":{"message":"The response was filtered due to the prompt triggering Azure OpenAI's content management policy.","code":"content_filter","status":400}}"#;
        let err = format_provider_http_error("groq", reqwest::StatusCode::BAD_REQUEST, body);
        assert_eq!(
            err.detail_message(),
            format!("groq 400 Bad Request: {CONTENT_FILTER_USER_MESSAGE}")
        );
        assert!(!err.detail_message().contains('{'));
    }

    #[test]
    fn format_provider_http_error_falls_back_to_body_snippet_for_non_json() {
        let body = "upstream gateway timeout while waiting for model";
        let err = format_provider_http_error("groq", reqwest::StatusCode::BAD_GATEWAY, body);
        assert_eq!(
            err.detail_message(),
            "groq 502 Bad Gateway: upstream gateway timeout while waiting for model"
        );
    }
}
