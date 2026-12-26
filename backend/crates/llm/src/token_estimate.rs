// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! Estimated input token counts for LLM messages (tiktoken; image heuristic).

use crate::openai_compat::{openai_chat_request_body, openai_tools_json_string};
use crate::{LlmMessage, LlmRole, LlmToolDef};
use base64::Engine;
use std::fmt::Write as _;
use tiktoken_rs::tokenizer::Tokenizer;
use tiktoken_rs::{CoreBPE, bpe_for_model, bpe_for_tokenizer};

/// Estimated input token breakdown for a message list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputTokenEstimate {
    pub text_tokens: u32,
    pub image_tokens: u32,
    pub tool_schema_tokens: u32,
    pub total_tokens: u32,
    pub encoding: &'static str,
}

/// Returns estimated input tokens for `messages` using the encoding for `model`.
#[must_use]
pub fn estimate_messages_input_tokens(model: &str, messages: &[LlmMessage]) -> InputTokenEstimate {
    let (bpe, encoding) = encoding_for_model(model);
    let mut text_tokens = 0u32;
    let mut image_tokens = 0u32;
    for m in messages {
        text_tokens = text_tokens.saturating_add(count_text_tokens(bpe, &m.content));
        if m.role == LlmRole::User
            && let Some(imgs) = m.images.as_ref()
        {
            for b64 in &imgs.base64 {
                image_tokens = image_tokens.saturating_add(estimate_image_tokens_from_base64(b64));
            }
        }
    }
    let total_tokens = text_tokens.saturating_add(image_tokens);
    InputTokenEstimate {
        text_tokens,
        image_tokens,
        tool_schema_tokens: 0,
        total_tokens,
        encoding,
    }
}

/// Estimated input tokens for a chat provider request (serialized HTTP body + breakdown).
#[must_use]
pub fn estimate_chat_request_input_tokens(
    model: &str,
    messages: &[LlmMessage],
    tools: Option<&[LlmToolDef]>,
) -> InputTokenEstimate {
    let (bpe, encoding) = encoding_for_model(model);
    let mut estimate = estimate_messages_input_tokens(model, messages);
    estimate.encoding = encoding;
    let tools_for_body = tools.filter(|t| !t.is_empty());
    if let Some(tools_ref) = tools_for_body {
        estimate.tool_schema_tokens = count_text_tokens(bpe, &openai_tools_json_string(tools_ref));
    }
    let body = openai_chat_request_body(messages, model, tools_for_body);
    let body_str = serde_json::to_string(&body).unwrap_or_else(|_| "{}".to_string());
    estimate.total_tokens = count_text_tokens(bpe, &body_str);
    estimate
}

/// Appends a token-estimate block to `out` for logging.
pub fn append_token_estimate_log_block(
    out: &mut String,
    estimate: &InputTokenEstimate,
    provider: &str,
    provider_limit: Option<u32>,
    normalized_system_chars: Option<usize>,
) {
    let _ = writeln!(out, "encoding: {}", estimate.encoding);
    let _ = writeln!(out, "estimated_text_tokens: {}", estimate.text_tokens);
    let _ = writeln!(out, "estimated_image_tokens: {}", estimate.image_tokens);
    if estimate.tool_schema_tokens > 0 {
        let _ = writeln!(
            out,
            "estimated_tool_schema_tokens: {}",
            estimate.tool_schema_tokens
        );
    }
    let content_subtotal = estimate
        .text_tokens
        .saturating_add(estimate.image_tokens)
        .saturating_add(estimate.tool_schema_tokens);
    if estimate.total_tokens > content_subtotal {
        let _ = writeln!(
            out,
            "estimated_body_framing_tokens: {}",
            estimate.total_tokens.saturating_sub(content_subtotal)
        );
    }
    let _ = writeln!(
        out,
        "estimated_total_input_tokens: {}",
        estimate.total_tokens
    );
    if let Some(chars) = normalized_system_chars {
        let _ = writeln!(out, "normalized_system_chars: {chars}");
    }
    if let Some(limit) = provider_limit {
        let _ = writeln!(out, "provider_limit_input_tokens: {limit}");
        let over = estimate.total_tokens > limit;
        let _ = writeln!(out, "over_provider_limit: {over}");
        if over {
            tracing::warn!(
                provider = %provider,
                estimated_total = estimate.total_tokens,
                provider_limit = limit,
                step = "llm_input_over_provider_limit",
                "Estimated input tokens exceed provider limit"
            );
        }
    }
    let _ = writeln!(out);
}

fn encoding_for_model(model: &str) -> (&'static CoreBPE, &'static str) {
    if let Ok(bpe) = bpe_for_model(model) {
        return (bpe, model_encoding_name(model));
    }
    if let Ok(bpe) = bpe_for_tokenizer(Tokenizer::O200kBase) {
        return (bpe, "o200k_base");
    }
    let bpe = bpe_for_tokenizer(Tokenizer::Cl100kBase).expect("cl100k_base tokenizer");
    (bpe, "cl100k_base")
}

fn model_encoding_name(model: &str) -> &'static str {
    let lower = model.to_ascii_lowercase();
    if lower.contains("gpt-4o")
        || lower.contains("gpt-4.1")
        || lower.contains("gpt-5")
        || lower.contains("o1")
        || lower.contains("o3")
        || lower.contains("o4")
    {
        "o200k_base"
    } else {
        "cl100k_base"
    }
}

fn count_text_tokens(bpe: &CoreBPE, text: &str) -> u32 {
    u32::try_from(bpe.encode_with_special_tokens(text).len()).unwrap_or(u32::MAX)
}

/// OpenAI-style vision tiling heuristic: 85 base + 170 per 512px tile after scaling.
fn estimate_image_tokens_from_base64(b64: &str) -> u32 {
    let Some((w, h)) = png_dimensions_from_base64(b64) else {
        return 765;
    };
    estimate_vision_tokens_for_dimensions(w, h)
}

fn estimate_vision_tokens_for_dimensions(width: u32, height: u32) -> u32 {
    let (w, h) = scale_to_max_square(width, height, 2048);
    let (w, h) = scale_shortest_side(w, h, 768);
    let tiles_w = w.div_ceil(512);
    let tiles_h = h.div_ceil(512);
    85u32.saturating_add(170u32.saturating_mul(tiles_w.saturating_mul(tiles_h)))
}

fn scale_to_max_square(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max {
        return (w, h);
    }
    let long = w.max(h);
    (
        scale_by_ratio(w, u64::from(max), u64::from(long)),
        scale_by_ratio(h, u64::from(max), u64::from(long)),
    )
}

fn scale_shortest_side(w: u32, h: u32, target: u32) -> (u32, u32) {
    let short = w.min(h);
    if short <= target {
        return (w, h);
    }
    (
        scale_by_ratio(w, u64::from(target), u64::from(short)),
        scale_by_ratio(h, u64::from(target), u64::from(short)),
    )
}

fn scale_by_ratio(dim: u32, num: u64, den: u64) -> u32 {
    let scaled = (u64::from(dim).saturating_mul(num) / den).max(1);
    u32::try_from(scaled).unwrap_or(u32::MAX)
}

fn png_dimensions_from_base64(b64: &str) -> Option<(u32, u32)> {
    let data = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    if data.len() < 24 || data.get(0..8) != Some(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let width = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
    Some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_token_count_nonzero() {
        let messages = [LlmMessage::system("Hello world")];
        let est = estimate_messages_input_tokens("gpt-4o-mini", &messages);
        assert!(est.text_tokens > 0);
        assert_eq!(est.image_tokens, 0);
        assert_eq!(est.encoding, "o200k_base");
    }

    #[test]
    fn image_heuristic_uses_tiles() {
        let tokens = estimate_vision_tokens_for_dimensions(1024, 768);
        assert!(tokens >= 85);
        assert!(tokens <= 10_000);
    }

    #[test]
    fn chat_request_without_tools_includes_body_framing() {
        let messages = [LlmMessage::system("Hello world")];
        let msg_est = estimate_messages_input_tokens("gpt-4o-mini", &messages);
        let chat_est = estimate_chat_request_input_tokens("gpt-4o-mini", &messages, None);
        assert_eq!(chat_est.tool_schema_tokens, 0);
        assert!(chat_est.total_tokens >= msg_est.total_tokens);
    }

    #[test]
    fn chat_request_with_tools_includes_tool_schema_tokens() {
        let messages = [LlmMessage::system("Hello world")];
        let tools = [LlmToolDef {
            name: "market_ohlc".to_string(),
            description: "OHLC candles".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "symbol": { "type": "string" },
                    "interval": { "type": "string" },
                },
                "required": ["symbol", "interval"],
            }),
        }];
        let msg_est = estimate_messages_input_tokens("gpt-4o-mini", &messages);
        let chat_est = estimate_chat_request_input_tokens("gpt-4o-mini", &messages, Some(&tools));
        assert!(chat_est.tool_schema_tokens > 0);
        assert!(
            chat_est.total_tokens
                >= msg_est
                    .total_tokens
                    .saturating_add(chat_est.tool_schema_tokens)
        );
    }

    #[test]
    fn gpt_4_1_nano_uses_o200k_base() {
        let messages = [LlmMessage::system("Hello world")];
        let est = estimate_chat_request_input_tokens("gpt-4.1-nano", &messages, None);
        assert_eq!(est.encoding, "o200k_base");
    }
}
