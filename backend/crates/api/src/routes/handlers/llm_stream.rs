// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! WebSocket handler for streaming LLM chat. First text frame = `LlmChatRequest`; server streams chunks or sends one-shot reply.

use crate::constants::LLM_MAX_PAYLOAD_SIZE;
use crate::conversation_messages;
use crate::error::ApiError;
use crate::routes::handlers::llm::{
    LlmChatRequest, LlmMessageRequest, LlmRequestCredentials, LlmRoleRouting, PrecomputeConfigDto,
    build_llm_router, build_messages_and_router, parse_provider, redact_credentials_json_preview,
    resolve_finance_model, resolve_global_illustration_service,
    resolve_illustration_model_for_request, resolve_pattern_vision_model,
};
use actix_web::{HttpRequest, ResponseError, Result as ActixResult, get, web::Data, web::Payload};
use actix_ws::{AggregatedMessage, AggregatedMessageStream};
use base64::Engine;
use chrono::{TimeZone, Utc};
use futures_util::{Stream, StreamExt};
use open_trading_api::prompts::{
    chat_system_prompt, finance_engine_system_prompt, finance_pattern_reco_user_suffix,
    pattern_illustration_prompt, pattern_recognition_vision_prompt, vision_summary_system_prompt,
};
use open_trading_exchange::Exchange;
use open_trading_indicators::{Ohlcv, macd, mfi, rsi, window_summary};
use open_trading_llm::ToolProvider;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use std::fmt::Write as FmtWrite;
use std::fs::{self, OpenOptions};
use std::io::Write as IoWrite;
use tracing::{info, info_span, warn};

#[derive(Serialize)]
struct ChunkFrame {
    r#type: &'static str,
    content: String,
}

#[derive(Serialize)]
struct DoneFrame {
    r#type: &'static str,
}

#[derive(Serialize)]
struct ErrorFrame {
    r#type: &'static str,
    error: String,
}

#[derive(Serialize)]
struct StatusFrame<'a> {
    r#type: &'static str,
    phase: &'a str,
    model: &'a str,
    provider: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage_input_tokens: Option<u32>,
}

/// Structured plan payload carried on the stream (no re-parse of free text).
#[derive(Clone, Debug, Serialize)]
pub struct PlanPayload {
    pub direction: String,
    pub entry: String,
    pub targets: Vec<String>,
    pub invalidation: String,
    pub timing: String,
}

#[derive(Serialize)]
struct PlanFrame {
    r#type: &'static str,
    plan: PlanPayload,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct PatternLevelPayload {
    #[serde(default)]
    label: String,
    #[serde(default)]
    price: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct PatternLinePayload {
    #[serde(default)]
    label: String,
    #[serde(rename = "fromTime")]
    #[serde(default)]
    from_time: f64,
    #[serde(rename = "fromPrice")]
    #[serde(default)]
    from_price: f64,
    #[serde(rename = "toTime")]
    #[serde(default)]
    to_time: f64,
    #[serde(rename = "toPrice")]
    #[serde(default)]
    to_price: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct PatternPayload {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    bias: String,
    #[serde(default)]
    confidence: f64,
    #[serde(default)]
    breakout_direction: String,
    #[serde(default)]
    start_time: f64,
    #[serde(default)]
    end_time: f64,
    #[serde(default)]
    levels: Vec<PatternLevelPayload>,
    #[serde(default)]
    targets: Vec<f64>,
    #[serde(default)]
    invalidation: f64,
    #[serde(default)]
    lines: Vec<PatternLinePayload>,
    #[serde(default)]
    comment: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct PatternDetectionResult {
    #[serde(default)]
    patterns: Vec<PatternPayload>,
}

#[derive(Serialize)]
struct PatternFrame {
    r#type: &'static str,
    payload: PatternDetectionResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    chart_viewport: Option<crate::routes::handlers::llm::ChartViewportDto>,
}

fn send_chunk(s: &str) -> String {
    serde_json::to_string(&ChunkFrame {
        r#type: "chunk",
        content: s.to_string(),
    })
    .unwrap_or_default()
}

fn send_done() -> String {
    serde_json::to_string(&DoneFrame { r#type: "done" }).unwrap_or_default()
}

fn send_error(msg: &str) -> String {
    serde_json::to_string(&ErrorFrame {
        r#type: "error",
        error: msg.to_string(),
    })
    .unwrap_or_default()
}

fn send_status(phase: &str, model: &str, provider: &str) -> String {
    send_phase_status(phase, model, provider, None, None)
}

fn send_phase_status(
    phase: &str,
    model: &str,
    provider: &str,
    input_tokens: Option<u32>,
    usage_input_tokens: Option<u32>,
) -> String {
    serde_json::to_string(&StatusFrame {
        r#type: "status",
        phase,
        model,
        provider,
        input_tokens,
        usage_input_tokens,
    })
    .unwrap_or_default()
}

async fn emit_phase_status(
    session: &mut actix_ws::Session,
    phase: &str,
    model: &str,
    provider: &str,
    input_tokens: Option<u32>,
    usage_input_tokens: Option<u32>,
) {
    let _ = session
        .text(send_phase_status(
            phase,
            model,
            provider,
            input_tokens,
            usage_input_tokens,
        ))
        .await;
}

fn send_plan(plan: &PlanPayload) -> String {
    serde_json::to_string(&PlanFrame {
        r#type: "plan",
        plan: plan.clone(),
    })
    .unwrap_or_default()
}

fn send_pattern(
    payload: &PatternDetectionResult,
    chart_viewport: Option<&crate::routes::handlers::llm::ChartViewportDto>,
) -> String {
    serde_json::to_string(&PatternFrame {
        r#type: "pattern",
        payload: payload.clone(),
        chart_viewport: chart_viewport.cloned(),
    })
    .unwrap_or_default()
}

#[derive(Serialize)]
struct PatternIllustrationFrame {
    r#type: &'static str,
    #[serde(rename = "dataUrl")]
    data_url: String,
    label: &'static str,
}

fn send_pattern_illustration(data_url: &str) -> String {
    serde_json::to_string(&PatternIllustrationFrame {
        r#type: "pattern_illustration",
        data_url: data_url.to_string(),
        label: "AI illustrated chart",
    })
    .unwrap_or_default()
}

/// Deferred pattern illustration after chat completes.
#[derive(Clone)]
struct PatternIllustrationJob {
    provider_id: String,
    illustration_model: String,
    api: open_trading_llm::IllustrationApiConfig,
    image_b64: String,
    detection: PatternDetectionResult,
}

/// Extracts and validates plan JSON from LLM content. All fields required including timing.
fn parse_plan_from_content(content: &str) -> Option<PlanPayload> {
    let raw = content.trim();
    if raw.is_empty() {
        return None;
    }
    collect_json_object_candidates(raw)
        .into_iter()
        .find_map(|json_str| plan_payload_from_json_str(&json_str))
}

/// Fenced code blocks first, then each brace-balanced `{…}` substring (deduped).
fn collect_json_object_candidates(content: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    collect_fenced_json_blocks(content, &mut candidates);
    let mut offset = 0;
    while let Some(rel) = content[offset..].find('{') {
        let start = offset + rel;
        if let Some(obj) = extract_balanced_json_object(content, start)
            && !candidates.iter().any(|existing| existing == &obj)
        {
            candidates.push(obj);
        }
        offset = start + 1;
    }
    candidates
}

fn collect_fenced_json_blocks(content: &str, out: &mut Vec<String>) {
    let mut search_from = 0;
    while let Some(start) = content[search_from..].find("```") {
        let abs_start = search_from + start;
        let after = &content[abs_start + 3..];
        let lang_end = after.find('\n').unwrap_or(after.len());
        let rest = &after[lang_end..];
        if let Some(end_rel) = rest.find("```") {
            let block = rest[..end_rel].trim();
            if !block.is_empty() {
                out.push(block.to_string());
            }
            search_from = abs_start + 3 + lang_end + end_rel + 3;
        } else {
            break;
        }
    }
}

fn plan_payload_from_json_str(json_str: &str) -> Option<PlanPayload> {
    let o: serde_json::Value = serde_json::from_str(json_str.trim()).ok()?;
    let obj = o.as_object()?;
    let direction = obj.get("direction")?.as_str()?.to_string();
    let entry = obj.get("entry")?.as_str()?.to_string();
    let targets: Vec<String> = obj
        .get("targets")?
        .as_array()?
        .iter()
        .map(|t| {
            t.as_str()
                .map(String::from)
                .or_else(|| t.as_f64().map(|n| n.to_string()))
                .unwrap_or_default()
        })
        .collect();
    let invalidation = obj.get("invalidation")?.as_str()?.to_string();
    let timing = obj.get("timing")?.as_str()?.to_string();
    if timing.is_empty() {
        return None;
    }
    Some(PlanPayload {
        direction,
        entry,
        targets,
        invalidation,
        timing,
    })
}

const FINANCE_BLOCK_HEADER: &str = "Finance analysis of precomputed market data (authoritative):";
const COMPUTE_PLAN_LEVELS_TOOL: &str = "compute_plan_levels";

/// Returns the finance block body from a user message, if present.
fn extract_finance_block(content: &str) -> Option<&str> {
    let idx = content.find(FINANCE_BLOCK_HEADER)?;
    Some(content[idx + FINANCE_BLOCK_HEADER.len()..].trim_start())
}

/// True when the last user message contains a parseable plan in the finance block.
fn finance_plan_ready(messages: &[open_trading_llm::LlmMessage]) -> bool {
    extract_finance_block(&last_user_content(messages))
        .is_some_and(|block| parse_plan_from_content(block).is_some())
}

/// Parses plan JSON from chat reply, falling back to the finance block in the user message.
fn resolve_plan_from_messages(
    messages: &[open_trading_llm::LlmMessage],
    chat_content: &str,
) -> Option<PlanPayload> {
    parse_plan_from_content(chat_content).or_else(|| {
        extract_finance_block(&last_user_content(messages)).and_then(parse_plan_from_content)
    })
}

/// Appends `compute_plan_levels_allowed` turn flag after finance has run.
fn append_compute_plan_levels_allowed_flag(
    messages: &mut [open_trading_llm::LlmMessage],
    request_plan: bool,
) {
    let allowed = request_plan && !finance_plan_ready(messages);
    let line = format!(
        "This turn: compute_plan_levels_allowed = {}.",
        if allowed { "true" } else { "false" }
    );
    if let Some(user_msg) = messages
        .iter_mut()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
    {
        if user_msg
            .content
            .contains("This turn: compute_plan_levels_allowed =")
        {
            return;
        }
        let _ = FmtWrite::write_fmt(&mut user_msg.content, std::format_args!("\n{line}"));
    }
}

/// Outcome from the pattern-recognition vision step.
struct PatternRecognitionOutcome {
    detection: PatternDetectionResult,
    parse_ok: bool,
    /// Set when the vision LLM call failed (e.g. rate limit); distinct from JSON parse failure.
    vision_error: Option<String>,
    /// Serde/extraction detail when `parse_ok` is false.
    parse_error: Option<String>,
}

/// Result of generic vision pipeline before finance; pattern images retained for a later step.
struct VisionPipelineOutcome {
    screenshot_images: Option<Vec<String>>,
    /// All screenshots resolved for this request (before pattern/generic split).
    all_screenshot_images: Vec<String>,
    pattern_images: Vec<String>,
    pattern_entries: Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>,
    vision_model: String,
    /// Set when the generic vision LLM call failed (e.g. rate limit, token cap).
    generic_vision_failed: bool,
}

/// Outcome from `run_vision_step` (generic screenshot summary).
struct VisionStepOutcome {
    screenshot_images: Option<Vec<String>>,
    llm_failed: bool,
}

/// Finance-suggested pattern id before pattern vision confirms on the screenshot.
#[derive(Clone, Debug, Deserialize)]
pub struct PatternCandidate {
    pub id: String,
    #[serde(default)]
    pub reason: String,
}

/// Raw finance step output before append to the user message.
struct FinanceSummaryOutcome {
    block: String,
    pattern_candidates: Vec<PatternCandidate>,
    /// Set when the finance LLM call failed (e.g. rate limit, token cap).
    llm_failed: bool,
}

const USER_VISIBLE_DETAIL_MAX_LEN: usize = 500;

fn truncate_user_visible(text: &str) -> String {
    if text.chars().count() <= USER_VISIBLE_DETAIL_MAX_LEN {
        return text.to_string();
    }
    let mut out: String = text.chars().take(USER_VISIBLE_DETAIL_MAX_LEN).collect();
    out.push('…');
    out
}

struct PatternDetectionParseOutcome {
    detection: Option<PatternDetectionResult>,
    error: Option<String>,
    extracted_json: Option<String>,
}

fn extract_balanced_json_object(raw: &str, start: usize) -> Option<String> {
    let mut depth: i32 = 0;
    let mut end = start;
    for (i, c) in raw[start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = start + i + c.len_utf8();
                    break;
                }
            }
            _ => {}
        }
    }
    if depth == 0 && end > start {
        Some(raw[start..end].to_string())
    } else {
        None
    }
}

fn extract_pattern_detection_json_str(content: &str) -> Option<String> {
    let raw = content.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(start) = raw.find("```") {
        let after = &raw[start + 3..];
        let lang_end = after.find('\n').unwrap_or(after.len());
        let rest = after.get(lang_end..)?.trim_start();
        if let Some(end_fence) = rest.find("```") {
            let block = rest.get(..end_fence)?.trim();
            if !block.is_empty() {
                return Some(block.to_string());
            }
        }
    }
    if let Some(json) = extract_json_object_with_key(raw, "patterns") {
        return Some(json);
    }
    if let Some(idx) = raw.find("{\"patterns\"") {
        return extract_balanced_json_object(raw, idx);
    }
    if raw.starts_with('{') {
        return Some(raw.to_string());
    }
    None
}

fn value_to_f64(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => {
            let t = s.replace(['$', ',', ' '], "");
            if t.is_empty() { None } else { t.parse().ok() }
        }
        serde_json::Value::Null => Some(0.0),
        _ => None,
    }
}

fn line_coord(obj: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> f64 {
    for key in keys {
        if let Some(v) = obj.get(*key)
            && let Some(n) = value_to_f64(v)
        {
            return n;
        }
    }
    0.0
}

fn parse_pattern_line_lenient(v: &serde_json::Value) -> PatternLinePayload {
    let obj = v.as_object();
    let label = obj
        .and_then(|o| o.get("label"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let from_time = obj.map_or(0.0, |o| line_coord(o, &["fromTime", "from_time"]));
    let from_price = obj.map_or(0.0, |o| line_coord(o, &["fromPrice", "from_price"]));
    let to_time = obj.map_or(0.0, |o| line_coord(o, &["toTime", "to_time"]));
    let to_price = obj.map_or(0.0, |o| line_coord(o, &["toPrice", "to_price"]));
    PatternLinePayload {
        label,
        from_time,
        from_price,
        to_time,
        to_price,
    }
}

fn parse_pattern_level_lenient(v: &serde_json::Value) -> PatternLevelPayload {
    let obj = v.as_object();
    let label = obj
        .and_then(|o| o.get("label"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let price = obj
        .and_then(|o| o.get("price"))
        .and_then(value_to_f64)
        .unwrap_or(0.0);
    PatternLevelPayload { label, price }
}

fn parse_pattern_payload_lenient(v: &serde_json::Value) -> PatternPayload {
    let obj = v.as_object();
    let get_str = |key: &str| -> String {
        obj.and_then(|o| o.get(key))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    let targets = obj
        .and_then(|o| o.get("targets"))
        .and_then(|t| t.as_array())
        .map_or_default(|arr| arr.iter().filter_map(value_to_f64).collect());
    let levels = obj
        .and_then(|o| o.get("levels"))
        .and_then(|t| t.as_array())
        .map_or_default(|arr| arr.iter().map(parse_pattern_level_lenient).collect());
    let lines = obj
        .and_then(|o| o.get("lines"))
        .and_then(|t| t.as_array())
        .map_or_default(|arr| arr.iter().map(parse_pattern_line_lenient).collect());
    PatternPayload {
        id: get_str("id"),
        name: get_str("name"),
        bias: get_str("bias"),
        confidence: obj
            .and_then(|o| o.get("confidence"))
            .and_then(value_to_f64)
            .unwrap_or(0.0),
        breakout_direction: get_str("breakout_direction"),
        start_time: obj
            .and_then(|o| o.get("start_time"))
            .and_then(value_to_f64)
            .unwrap_or(0.0),
        end_time: obj
            .and_then(|o| o.get("end_time"))
            .and_then(value_to_f64)
            .unwrap_or(0.0),
        levels,
        targets,
        invalidation: obj
            .and_then(|o| o.get("invalidation"))
            .and_then(value_to_f64)
            .unwrap_or(0.0),
        lines,
        comment: get_str("comment"),
    }
}

fn parse_pattern_detection_lenient(json_str: &str) -> Result<PatternDetectionResult, String> {
    let root: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("invalid JSON: {e}"))?;
    let patterns_val = root
        .get("patterns")
        .ok_or_else(|| "missing \"patterns\" key".to_string())?;
    let patterns_arr = patterns_val
        .as_array()
        .ok_or_else(|| "\"patterns\" is not an array".to_string())?;
    let patterns = patterns_arr
        .iter()
        .map(parse_pattern_payload_lenient)
        .collect();
    Ok(PatternDetectionResult { patterns })
}

/// Extracts and parses pattern-detection JSON from LLM content (fenced block, `patterns` key, or bare object).
fn parse_pattern_detection_from_content(content: &str) -> PatternDetectionParseOutcome {
    let Some(json_str) = extract_pattern_detection_json_str(content) else {
        return PatternDetectionParseOutcome {
            detection: None,
            error: Some(format!(
                "no JSON object with \"patterns\" found in vision output ({} chars)",
                content.trim().len()
            )),
            extracted_json: None,
        };
    };
    match serde_json::from_str::<PatternDetectionResult>(&json_str) {
        Ok(detection) => PatternDetectionParseOutcome {
            detection: Some(detection),
            error: None,
            extracted_json: Some(json_str),
        },
        Err(strict_err) => match parse_pattern_detection_lenient(&json_str) {
            Ok(detection) => PatternDetectionParseOutcome {
                detection: Some(detection),
                error: None,
                extracted_json: Some(json_str),
            },
            Err(lenient_err) => PatternDetectionParseOutcome {
                detection: None,
                error: Some(format!(
                    "strict JSON parse: {strict_err}; lenient parse: {lenient_err}"
                )),
                extracted_json: Some(json_str),
            },
        },
    }
}

fn format_pattern_vision_parse_user_message(parse_error: &str) -> String {
    format!(
        "Pattern recognition failed: {}",
        truncate_user_visible(parse_error)
    )
}

/// Extracts a JSON object containing `key` from LLM content (fenced block or bare object).
fn extract_json_object_with_key(content: &str, key: &str) -> Option<String> {
    let marker = format!("\"{key}\"");
    let key_idx = content.rfind(&marker)?;
    let start = content[..key_idx].rfind('{')?;
    let mut depth: i32 = 0;
    let mut end = start;
    for (i, c) in content[start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = start + i + c.len_utf8();
                    break;
                }
            }
            _ => {}
        }
    }
    if depth == 0 && end > start {
        Some(content[start..end].to_string())
    } else {
        None
    }
}

/// Parses finance `pattern_candidates` JSON from the finance model response.
fn parse_pattern_candidates_from_finance_content(content: &str) -> Vec<PatternCandidate> {
    #[derive(Deserialize)]
    struct CandidatesWrap {
        pattern_candidates: Vec<PatternCandidate>,
    }
    let raw = content.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    if let Some(json_str) = extract_json_object_with_key(raw, "pattern_candidates")
        && let Ok(w) = serde_json::from_str::<CandidatesWrap>(&json_str)
    {
        return w.pattern_candidates;
    }
    if let Some(start) = raw.find("```") {
        let after = &raw[start + 3..];
        let lang_end = after.find('\n').unwrap_or(after.len());
        let rest = after.get(lang_end..).unwrap_or("").trim_start();
        if let Some(end_fence) = rest.find("```") {
            let block = rest.get(..end_fence).unwrap_or("").trim();
            if let Ok(w) = serde_json::from_str::<CandidatesWrap>(block) {
                return w.pattern_candidates;
            }
        }
    }
    Vec::new()
}

fn format_finance_plan_for_pattern_vision(plan: &PlanPayload) -> String {
    let targets = plan.targets.join(", ");
    format!(
        "\n\n---\nTrading plan from finance (align pattern JSON to these levels):\n\
Direction: {}\nEntry: {}\nTargets: {}\nInvalidation: {}\n\
Use the same target and invalidation prices in `patterns[0]`. \
Match `bias` and `breakout_direction` to direction.\n",
        plan.direction, plan.entry, targets, plan.invalidation
    )
}

fn format_finance_candidates_for_pattern_vision(candidates: &[PatternCandidate]) -> String {
    if candidates.is_empty() {
        return String::from(
            "\n\n(No finance candidates this turn.)\n\
Use the canonical catalog and screenshot to pick the best-matching pattern. \
You must still return at least one entry in `patterns` with full geometry — an empty array is not accepted.\n\n",
        );
    }
    let mut out =
        String::from("\n\n---\nFinance pattern candidates (hypotheses — not a shortlist):\n");
    for (i, c) in candidates.iter().enumerate() {
        let _ = writeln!(&mut out, "{}. {} — {}", i + 1, c.id.trim(), c.reason.trim());
    }
    let _ = writeln!(
        &mut out,
        "\nHow to use these: the canonical catalog defines allowed ids; candidates are starting hypotheses \
from market-structure analysis. Pick `patterns[0]` as the single best catalog match for the screenshot — \
whether or not it appears above. If ambiguous, commit to the closest match with lower `confidence` and \
explain in `comment`. Never return an empty `patterns` array. Include at least two `lines` (upper and lower boundary).\n"
    );
    out
}

const fn clamp_bar_index(value: f64, max_index: f64) -> f64 {
    value.clamp(0.0, max_index)
}

/// Clamps pattern bar indices and line endpoints to the visible window `0..=max_index`.
fn clamp_pattern_bar_indices(
    pattern: &mut PatternPayload,
    bar_count: u32,
    last_candle_index: Option<u32>,
) -> bool {
    if bar_count == 0 {
        return false;
    }
    let max_index = f64::from(
        last_candle_index
            .filter(|&idx| idx < bar_count)
            .unwrap_or_else(|| bar_count.saturating_sub(1)),
    );
    let mut changed = false;
    let mut clamp_field = |value: &mut f64| {
        let clamped = clamp_bar_index(*value, max_index);
        if (clamped - *value).abs() > f64::EPSILON {
            changed = true;
            *value = clamped;
        }
    };
    clamp_field(&mut pattern.start_time);
    clamp_field(&mut pattern.end_time);
    for line in &mut pattern.lines {
        clamp_field(&mut line.from_time);
        clamp_field(&mut line.to_time);
    }
    changed
}

fn clamp_detection_bar_indices(
    detection: &mut PatternDetectionResult,
    bar_count: Option<u32>,
    last_candle_index: Option<u32>,
) {
    let Some(count) = bar_count.filter(|&c| c > 0) else {
        return;
    };
    for pattern in &mut detection.patterns {
        if clamp_pattern_bar_indices(pattern, count, last_candle_index) {
            info!(
                step = "pattern_bar_indices_clamped",
                pattern_id = %pattern.id,
                bar_count = count,
                "llm_workflow clamped pattern bar indices to visible range"
            );
        }
    }
}

fn reconcile_detection_triangle_ids(detection: &mut PatternDetectionResult) {
    for pattern in &mut detection.patterns {
        let input = crate::pattern_geometry::TriangleReconcileInput {
            id: pattern.id.clone(),
            name: pattern.name.clone(),
            bias: pattern.bias.clone(),
            confidence: pattern.confidence,
            comment: pattern.comment.clone(),
            lines: pattern
                .lines
                .iter()
                .map(|line| crate::pattern_geometry::PatternLineInput {
                    label: line.label.clone(),
                    from_time: line.from_time,
                    from_price: line.from_price,
                    to_time: line.to_time,
                    to_price: line.to_price,
                })
                .collect(),
        };
        let result = crate::pattern_geometry::reconcile_triangle_pattern(&input);
        if result.changed {
            if let (Some(old_id), Some(new_id)) = (&result.old_id, &result.new_id) {
                info!(
                    step = "pattern_id_reconciled",
                    old_id = %old_id,
                    new_id = %new_id,
                    "llm_workflow reconciled pattern id from boundary geometry"
                );
            }
            pattern.id = result.id;
            pattern.name = result.name;
            pattern.confidence = result.confidence;
            pattern.comment = result.comment;
        }
    }
}

fn screenshot_entry_is_pattern_reco(chart_type: &str) -> bool {
    matches!(chart_type, "patternReco" | "pattern_reco")
}

fn has_pattern_reco_request(ctx: Option<&crate::routes::handlers::llm::LlmChatContext>) -> bool {
    ctx.is_some_and(|c| {
        c.request_pattern_reco.unwrap_or(false)
            || c.screenshot_image_entries.as_ref().is_some_and(|entries| {
                entries.iter().any(|e| {
                    e.chart_type
                        .as_deref()
                        .is_some_and(screenshot_entry_is_pattern_reco)
                })
            })
    })
}

fn has_pattern_illustration_request(
    ctx: Option<&crate::routes::handlers::llm::LlmChatContext>,
) -> bool {
    ctx.is_some_and(|c| c.request_pattern_illustration.unwrap_or(false))
}

fn build_pattern_illustration_prompt(detection: &PatternDetectionResult) -> String {
    let pattern_json = detection
        .patterns
        .first()
        .and_then(|p| serde_json::to_string_pretty(p).ok())
        .unwrap_or_else(|| "{\"patterns\":[]}".to_string());
    format!(
        "{}\n\n---\n\nStructured pattern (use exact price levels):\n```json\n{pattern_json}\n```",
        pattern_illustration_prompt()
    )
}

fn build_pattern_illustration_job(
    ctx: Option<&crate::routes::handlers::llm::LlmChatContext>,
    outcome: &PatternRecognitionOutcome,
    pattern_images: &[String],
) -> Option<PatternIllustrationJob> {
    if !has_pattern_illustration_request(ctx) {
        return None;
    }
    if !outcome.parse_ok || outcome.detection.patterns.is_empty() {
        return None;
    }
    if outcome.vision_error.is_some() {
        return None;
    }
    let global = resolve_global_illustration_service()?;
    let illustration_model =
        resolve_illustration_model_for_request(ctx.and_then(|c| c.illustration_model.as_deref()));
    if illustration_model.trim().is_empty() {
        return None;
    }
    let image_b64 = pattern_images.first()?.trim().to_string();
    if image_b64.is_empty() {
        return None;
    }
    Some(PatternIllustrationJob {
        provider_id: global.backend_id,
        illustration_model,
        api: global.api,
        image_b64,
        detection: outcome.detection.clone(),
    })
}

async fn run_pattern_illustration_step(
    session: &mut actix_ws::Session,
    job: &PatternIllustrationJob,
) {
    emit_phase_status(
        session,
        "illustration",
        &job.illustration_model,
        &job.provider_id,
        None,
        None,
    )
    .await;
    let image_png = match base64::engine::general_purpose::STANDARD.decode(&job.image_b64) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        Ok(_) => {
            warn!(
                step = "pattern_illustration_skipped",
                reason = "empty_image"
            );
            return;
        }
        Err(e) => {
            warn!(
                step = "pattern_illustration_skipped",
                reason = "invalid_base64",
                error = %e
            );
            return;
        }
    };
    let prompt = build_pattern_illustration_prompt(&job.detection);
    match open_trading_llm::edit_image(open_trading_llm::IllustrationEditParams {
        backend_id: &job.provider_id,
        api: job.api.clone(),
        model: &job.illustration_model,
        image_png: &image_png,
        prompt: &prompt,
    })
    .await
    {
        Ok(png) => {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
            let data_url = format!("data:image/png;base64,{b64}");
            let _ = session.text(send_pattern_illustration(&data_url)).await;
            info!(
                step = "pattern_illustration_done",
                bytes = png.len(),
                "llm_workflow"
            );
        }
        Err(e) => {
            warn!(
                step = "pattern_illustration_skipped",
                error = %e.user_message(),
                "llm_workflow"
            );
            let _ = session
                .text(send_chunk(
                    "Illustration skipped (image edit unavailable for this provider or model).",
                ))
                .await;
        }
    }
}

async fn finish_chat_with_optional_illustration(
    session: &mut actix_ws::Session,
    illustration: Option<&PatternIllustrationJob>,
) {
    if let Some(job) = illustration {
        run_pattern_illustration_step(session, job).await;
    }
    finish_stream(session).await;
}

/// Re-emits chat phase token estimate, then an error frame (same for every provider/model).
async fn emit_chat_phase_error(
    session: &mut actix_ws::Session,
    chat_model: &str,
    provider: &str,
    chat_input_tokens: Option<u32>,
    error_msg: &str,
) {
    if chat_input_tokens.is_some() {
        emit_phase_status(
            session,
            "chat",
            chat_model,
            provider,
            chat_input_tokens,
            None,
        )
        .await;
    }
    let _ = session.text(send_error(error_msg)).await;
}

/// Returns true when input guard blocked the turn (caller should return early).
async fn block_turn_on_input_guard(session: &mut actix_ws::Session, user_text: &str) -> bool {
    let decision = open_trading_llm::scan_user_input(user_text);
    if !decision.should_block {
        return false;
    }
    warn!(
        step = "llm_guard_input_block",
        scanner = ?decision.scanner,
        pattern = ?decision.pattern,
        "llm_guard blocked user input"
    );
    let _ = session
        .text(send_error(open_trading_llm::GUARD_REFUSAL_MESSAGE))
        .await;
    finish_stream(session).await;
    true
}

/// Returns true when output guard blocked the reply (caller should return early).
async fn block_turn_on_output_guard(
    session: &mut actix_ws::Session,
    chat_model: &str,
    provider: &str,
    chat_input_tokens: Option<u32>,
    content: &str,
) -> bool {
    let decision = open_trading_llm::scan_model_output(content);
    if !decision.should_block {
        return false;
    }
    warn!(
        step = "llm_guard_output_block",
        scanner = ?decision.scanner,
        pattern = ?decision.pattern,
        "llm_guard blocked model output"
    );
    emit_chat_phase_error(
        session,
        chat_model,
        provider,
        chat_input_tokens,
        open_trading_llm::GUARD_REFUSAL_MESSAGE,
    )
    .await;
    finish_stream(session).await;
    true
}

/// User screenshots vs pattern-reco capture, split by `chart_type` on each entry index.
struct ScreenshotAttachmentSplit {
    pattern_images: Vec<String>,
    pattern_entries: Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>,
    generic_images: Vec<String>,
    generic_entries: Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>,
}

fn split_screenshot_attachments(
    images: &[String],
    entries: Option<&[crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
) -> ScreenshotAttachmentSplit {
    let mut pattern_images = Vec::new();
    let mut pattern_entries = Vec::new();
    let mut generic_images = Vec::new();
    let mut generic_entries = Vec::new();
    for (i, img) in images.iter().enumerate() {
        let entry = entries.and_then(|e| e.get(i));
        let is_pattern = entry
            .and_then(|e| e.chart_type.as_deref())
            .is_some_and(screenshot_entry_is_pattern_reco);
        if is_pattern {
            pattern_images.push(img.clone());
            if let Some(e) = entry {
                pattern_entries.push(e.clone());
            }
        } else {
            generic_images.push(img.clone());
            if let Some(e) = entry {
                generic_entries.push(e.clone());
            }
        }
    }
    ScreenshotAttachmentSplit {
        pattern_images,
        pattern_entries,
        generic_images,
        generic_entries,
    }
}

/// When pattern reco was requested but no image was tagged `patternReco`, use the last screenshot (frontend appends pattern capture last).
fn resolve_pattern_vision_images(
    request_pattern_reco: bool,
    tagged_pattern_images: &[String],
    all_screenshots: &[String],
) -> Vec<String> {
    if !tagged_pattern_images.is_empty() {
        return tagged_pattern_images.to_vec();
    }
    if !request_pattern_reco || all_screenshots.is_empty() {
        return Vec::new();
    }
    warn!(
        step = "pattern_images_untagged_fallback",
        image_count = all_screenshots.len(),
        "pattern reco requested but no chart_type=patternReco tags; using last screenshot"
    );
    vec![all_screenshots[all_screenshots.len() - 1].clone()]
}

fn pattern_entries_for_vision_images(
    images: &[String],
    tagged_pattern_entries: &[crate::routes::handlers::llm::ScreenshotImageEntryDto],
    all_entries: Option<&[crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
    all_screenshots: &[String],
) -> Option<Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>> {
    if images.is_empty() {
        return None;
    }
    if tagged_pattern_entries.len() == images.len() {
        return Some(tagged_pattern_entries.to_vec());
    }
    if let Some(entries) = all_entries
        && entries.len() == all_screenshots.len()
        && images.len() == 1
    {
        let last = entries.last()?;
        if all_screenshots.last()? == &images[0] {
            return Some(vec![last.clone()]);
        }
    }
    None
}

fn screenshot_entries_for_images(
    images: &[String],
    entries: &[crate::routes::handlers::llm::ScreenshotImageEntryDto],
) -> Option<Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>> {
    if entries.len() == images.len() {
        Some(entries.to_vec())
    } else {
        None
    }
}

fn format_pattern_detection_for_context(
    result: &PatternDetectionResult,
    parse_ok: bool,
    vision_error: Option<&str>,
    parse_error: Option<&str>,
) -> String {
    let mut out = String::from("\n\n---\nPattern recognition (authoritative for this turn):\n");
    if let Some(err) = vision_error {
        let _ = writeln!(&mut out, "Pattern vision API error: {err}");
        return out;
    }
    if !parse_ok {
        if let Some(err) = parse_error {
            let _ = writeln!(&mut out, "Pattern vision JSON parse error: {err}");
        } else {
            out.push_str(
                "Pattern vision ran but structured output could not be parsed; treat as no patterns.\n",
            );
        }
        return out;
    }
    if result.patterns.is_empty() {
        out.push_str("Pattern vision could not produce geometry; no pattern drawn.\n");
        return out;
    }
    for (i, p) in result.patterns.iter().enumerate() {
        let _ = writeln!(&mut out, "\n{}. {} ({})", i + 1, p.name, p.id);
        if !p.bias.is_empty() {
            let _ = writeln!(&mut out, "   Bias: {}", p.bias);
        }
        if p.confidence > 0.0 {
            let _ = writeln!(&mut out, "   Confidence: {:.2}", p.confidence);
        }
        if !p.targets.is_empty() {
            let targets: Vec<String> = p.targets.iter().map(ToString::to_string).collect();
            let _ = writeln!(&mut out, "   Targets: {}", targets.join(", "));
        }
        if p.invalidation != 0.0 {
            let _ = writeln!(&mut out, "   Invalidation: {}", p.invalidation);
        }
        if !p.comment.is_empty() {
            let _ = writeln!(&mut out, "   Comment: {}", p.comment);
        }
    }
    out
}

fn append_pattern_detection_to_last_user_message(
    messages: &mut [open_trading_llm::LlmMessage],
    block: &str,
) {
    if block.trim().is_empty() {
        return;
    }
    if let Some(user_msg) = messages
        .iter_mut()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
    {
        user_msg.content.push_str(block);
    }
}

fn llm_error_display(e: &open_trading_llm::LlmError) -> String {
    e.user_message()
}

fn llm_error_log_display(e: &open_trading_llm::LlmError) -> String {
    e.detail_message()
}

fn ensure_llm_log_dir() {
    if let Err(e) = fs::create_dir_all(LLM_LOG_DIR) {
        warn!(error = %e, "Failed to create llm-logs directory");
    }
}

/// Reads the first aggregated text message and parses as `LlmChatRequest`. Returns `None` on close or invalid payload.
#[allow(clippy::future_not_send)]
async fn read_request(
    msg_stream: &mut AggregatedMessageStream,
    session: &mut actix_ws::Session,
) -> Option<LlmChatRequest> {
    info!(step = "read_request_waiting", "llm_workflow");
    loop {
        let Some(msg) = msg_stream.next().await else {
            info!(step = "read_request_stream_ended", "llm_workflow");
            return None;
        };
        let msg = match msg {
            Ok(m) => m,
            Err(e) => {
                info!(step = "read_request_stream_error", error = %e, "llm_workflow");
                return None;
            }
        };
        match &msg {
            AggregatedMessage::Ping(bytes) => {
                info!(
                    step = "read_request_ping",
                    len = bytes.len(),
                    "llm_workflow"
                );
                if session.pong(bytes).await.is_err() {
                    info!(step = "read_request_pong_failed", "llm_workflow");
                    return None;
                }
            }
            AggregatedMessage::Text(text) => {
                let s: &str = text.as_ref();
                info!(step = "read_request_text", len = s.len(), "llm_workflow");
                match serde_json::from_str::<LlmChatRequest>(s) {
                    Ok(req) => {
                        info!(step = "read_request_parsed", model = %req.model, "llm_workflow");
                        return Some(req);
                    }
                    Err(e) => {
                        info!(
                            step = "read_request_parse_failed",
                            error = %e,
                            preview = %redact_credentials_json_preview(s),
                            "llm_workflow"
                        );
                        let _ = session.text(send_error("invalid request JSON")).await;
                    }
                }
            }
            AggregatedMessage::Close(reason) => {
                info!(step = "read_request_close", ?reason, "llm_workflow");
                return None;
            }
            AggregatedMessage::Binary(bin) => {
                info!(
                    step = "read_request_binary",
                    len = bin.len(),
                    "llm_workflow"
                );
            }
            AggregatedMessage::Pong(_) => {
                info!(step = "read_request_pong", "llm_workflow");
            }
        }
    }
}

fn format_no_response_message(provider: &str, model: &str, detail: Option<&str>) -> String {
    let hint = if provider == "ollama" {
        "Check that Ollama is running and the model is loaded."
    } else {
        "Check API key in LLM Settings and that the model is available."
    };
    detail.filter(|d| !d.trim().is_empty()).map_or_else(
        || format!("No response from {provider} model {model}. {hint}"),
        |d| format!("No response from {provider} model {model}: {d}"),
    )
}

/// Max WebSocket frame size for the first client message (request with optional screenshots). Same as HTTP body limit for consistent behavior.
const LLM_WS_MAX_FRAME_SIZE: usize = LLM_MAX_PAYLOAD_SIZE;

const MAX_TOOL_ROUNDS: u32 = 10;

const LLM_LOG_DIR: &str = "llm-logs";
const CHAT_LLM_DATA_PATH: &str = "llm-logs/chat_llm_data.txt";
const CHAT_LLM_PROMPT_PATH: &str = "llm-logs/chat_llm_prompt.txt";
const FINANCE_LLM_DATA_PATH: &str = "llm-logs/finance_llm_data.txt";
const FINANCE_LLM_PROMPT_PATH: &str = "llm-logs/finance_llm_prompt.txt";
const FINANCE_LLM_SUMMARY_PATH: &str = "llm-logs/finance_llm_summary.txt";
const VISION_LLM_PROMPT_PATH: &str = "llm-logs/vision_llm_prompt.txt";
const VISION_LLM_SUMMARY_PATH: &str = "llm-logs/vision_llm_summary.txt";
const PATTERN_VISION_LLM_PROMPT_PATH: &str = "llm-logs/pattern_vision_llm_prompt.txt";
const PATTERN_VISION_LLM_RAW_PATH: &str = "llm-logs/pattern_vision_llm_raw.txt";

fn finance_llm_enabled() -> bool {
    std::env::var("FINANCE_LLM_ENABLED").map_or(true, |v| v.eq_ignore_ascii_case("true"))
}

fn conversation_window_already_has_user_message(
    rows: &[conversation_messages::ConversationMessageRow],
    new_user_message: &str,
) -> bool {
    let trimmed = new_user_message.trim();
    if trimmed.is_empty() {
        return false;
    }
    rows.last()
        .is_some_and(|row| row.role == "user" && row.content.trim() == trimmed)
}

#[allow(clippy::future_not_send)]
async fn build_rewrite_request(
    req: &mut LlmChatRequest,
    db: &DatabaseConnection,
    session: &mut actix_ws::Session,
    session_user_id: &str,
) -> Result<(), ()> {
    if req.conversation_id.is_some() && req.message.as_ref().is_some_and(|s| !s.trim().is_empty()) {
        let conversation_id = req.conversation_id.unwrap();
        let user_id = session_user_id.to_string();
        let new_user_message = req.message.clone().unwrap_or_default();
        let window_limit = conversation_messages::conversation_window();
        match conversation_messages::fetch_window(db, conversation_id, &user_id, window_limit).await
        {
            Ok(rows) => {
                let mut messages: Vec<LlmMessageRequest> = rows
                    .iter()
                    .map(|r| LlmMessageRequest::new(r.role.clone(), r.content.clone()))
                    .collect();
                let trimmed = new_user_message.trim();
                if !conversation_window_already_has_user_message(&rows, trimmed) {
                    messages.push(LlmMessageRequest::new("user", trimmed));
                }
                *req = LlmChatRequest::with_messages(
                    messages,
                    req.context.clone(),
                    req.provider.clone(),
                    req.model.clone(),
                    req.credentials.clone(),
                );
                Ok(())
            }
            Err(e) => {
                warn!(error = %e, "Failed to fetch conversation window");
                let _ = session
                    .text(send_error("Conversation not found or access denied"))
                    .await;
                Err(())
            }
        }
    } else {
        Ok(())
    }
}

/// All inputs for the tools path (avoids too many arguments).
struct RunToolsParams<'a> {
    router: &'a open_trading_llm::LlmRouter,
    provider: open_trading_llm::LlmProvider,
    messages: &'a [open_trading_llm::LlmMessage],
    chat_model: &'a str,
    finance_model: &'a str,
    tools_provider: &'a dyn open_trading_llm::ToolProvider,
    /// When true, finance model should include a structured plan; when false, analysis only.
    request_plan: bool,
    /// Local tiktoken estimate for the chat messages (shown as est in UI).
    chat_input_tokens: Option<u32>,
    illustration_after_chat: Option<&'a PatternIllustrationJob>,
}

/// Inputs for the non-streaming chat path (avoids too many arguments).
struct RunOneshotParams<'a> {
    router: &'a open_trading_llm::LlmRouter,
    provider: open_trading_llm::LlmProvider,
    messages: &'a [open_trading_llm::LlmMessage],
    chat_model: &'a str,
    request_plan: bool,
    input_tokens: Option<u32>,
    illustration_after_chat: Option<&'a PatternIllustrationJob>,
}

/// Wraps MCP client and runs feed tools in-process using live WS state.
struct ApiToolProvider {
    exchange_feeds: LlmExchangeFeedState,
    inner: std::sync::Arc<open_trading_llm::McpClient>,
}

#[async_trait::async_trait]
impl open_trading_llm::ToolProvider for ApiToolProvider {
    async fn list_tools(
        &self,
    ) -> Result<Vec<open_trading_llm::LlmToolDef>, open_trading_llm::LlmError> {
        self.inner.list_tools().await
    }

    async fn call_tool(
        &self,
        name: &str,
        arguments: &str,
    ) -> Result<String, open_trading_llm::LlmError> {
        if name == "feed_snapshot" {
            #[derive(serde::Deserialize)]
            struct FeedSnapshotArgs {
                symbol: String,
                exchange_id: u64,
                #[serde(default)]
                market_type: Option<String>,
            }
            let args: FeedSnapshotArgs =
                serde_json::from_str(trim_empty_as_object(arguments.trim())).map_err(|e| {
                    open_trading_llm::LlmError::ToolProvider(format!("feed_snapshot params: {e}"))
                })?;
            let sym = args.symbol.trim();
            let eid = args.exchange_id;
            let json = shared::markets::feed_snapshot_json(
                self.exchange_feeds.ticker_state.as_ref(),
                sym,
                eid,
                args.market_type.as_deref(),
            )
            .await
            .map_err(|e| open_trading_llm::LlmError::ToolProvider(format!("feed_snapshot: {e}")))?;
            Ok(serde_json::to_string(&json).unwrap_or_else(|_| "null".to_string()))
        } else if name == "market_orderbook" {
            #[derive(serde::Deserialize)]
            struct MarketOrderbookArgs {
                symbol: String,
                exchange_id: u64,
                market_type: String,
                #[serde(default)]
                depth: Option<u16>,
            }
            let args: MarketOrderbookArgs =
                serde_json::from_str(trim_empty_as_object(arguments.trim())).map_err(|e| {
                    open_trading_llm::LlmError::ToolProvider(format!(
                        "market_orderbook params: {e}"
                    ))
                })?;
            let json = shared::markets::market_orderbook_response(
                shared::markets::MarketOrderbookParams {
                    exchange_id: args.exchange_id,
                    symbol: args.symbol.trim().to_string(),
                    market_type: Some(args.market_type),
                    depth: args.depth,
                },
                Some(self.exchange_feeds.order_book_state.as_ref()),
                Some(self.exchange_feeds.order_book_registry.as_ref()),
            )
            .await
            .map_err(|e| {
                open_trading_llm::LlmError::ToolProvider(format!("market_orderbook: {e}"))
            })?;
            Ok(serde_json::to_string(&json).unwrap_or_else(|_| "null".to_string()))
        } else {
            self.inner.call_tool(name, arguments).await
        }
    }
}

/// Chat-phase tool provider: filters `compute_plan_levels` and normalizes its args.
struct ChatToolProvider {
    inner: ApiToolProvider,
    allow_compute_plan_levels: bool,
    sentiment_hint: Option<String>,
}

fn normalize_compute_plan_levels_args(
    arguments: &str,
    sentiment_hint: Option<&str>,
) -> Result<String, open_trading_llm::LlmError> {
    let raw = trim_empty_as_object(arguments.trim());
    let mut value: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
        open_trading_llm::LlmError::ToolProvider(format!("compute_plan_levels params: {e}"))
    })?;
    let Some(obj) = value.as_object_mut() else {
        return Err(open_trading_llm::LlmError::ToolProvider(
            "compute_plan_levels params must be a JSON object".into(),
        ));
    };
    match obj.get("context_summary") {
        None | Some(serde_json::Value::Null) => {
            obj.insert(
                "context_summary".to_string(),
                serde_json::Value::String(String::new()),
            );
        }
        Some(serde_json::Value::String(_)) => {}
        Some(_) => {
            return Err(open_trading_llm::LlmError::ToolProvider(
                "context_summary must be a string; use empty string if none".into(),
            ));
        }
    }
    if let Some(hint) = sentiment_hint.filter(|s| !s.trim().is_empty()) {
        let has_sentiment = obj
            .get("sentiment_hint")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        if !has_sentiment {
            obj.insert(
                "sentiment_hint".to_string(),
                serde_json::Value::String(hint.to_string()),
            );
        }
    }
    serde_json::to_string(&value).map_err(|e| {
        open_trading_llm::LlmError::ToolProvider(format!("compute_plan_levels params: {e}"))
    })
}

#[async_trait::async_trait]
impl open_trading_llm::ToolProvider for ChatToolProvider {
    async fn list_tools(
        &self,
    ) -> Result<Vec<open_trading_llm::LlmToolDef>, open_trading_llm::LlmError> {
        let mut tools = self.inner.list_tools().await?;
        if !self.allow_compute_plan_levels {
            tools.retain(|t| t.name != COMPUTE_PLAN_LEVELS_TOOL);
        }
        Ok(tools)
    }

    async fn call_tool(
        &self,
        name: &str,
        arguments: &str,
    ) -> Result<String, open_trading_llm::LlmError> {
        if name == COMPUTE_PLAN_LEVELS_TOOL {
            let normalized =
                normalize_compute_plan_levels_args(arguments, self.sentiment_hint.as_deref())?;
            return self.inner.call_tool(name, &normalized).await;
        }
        self.inner.call_tool(name, arguments).await
    }
}

fn trim_empty_as_object(s: &str) -> &str {
    if s.trim().is_empty() { "{}" } else { s.trim() }
}

const FINANCE_USER_SUFFIX_PLAN: &str = "\n\nThe user explicitly REQUESTS a structured trading plan. You MUST output: (1) your financial analysis first (bias, structure, timing, risk), then (2) one structured trading plan block: direction, entry, targets, invalidation, timing. Do not skip the analysis.";
const FINANCE_USER_SUFFIX_NO_PLAN: &str = "\n\nThe user EXPLICITLY DOES NOT REQUEST a structured trading plan. You MUST NOT output ANY structured trading plan, JSON plan, or plan section. Do NOT include headings or text like 'Structured Trading Plan', even with notes like '(Not requested)'. Provide analysis and reasoning ONLY.";

fn last_user_content(messages: &[open_trading_llm::LlmMessage]) -> String {
    messages
        .iter()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
        .map_or("", |m| m.content.as_str())
        .to_string()
}

fn ohlc_open_time_range(values: &[serde_json::Value]) -> Option<(i64, i64)> {
    let mut min_time: Option<i64> = None;
    let mut max_time: Option<i64> = None;
    for v in values {
        let t_opt = v.get("open_time").and_then(|x| {
            x.as_i64()
                .or_else(|| x.as_u64().and_then(|u| i64::try_from(u).ok()))
        });
        if let Some(t) = t_opt {
            match min_time {
                Some(current) if t < current => min_time = Some(t),
                None => min_time = Some(t),
                _ => {}
            }
            match max_time {
                Some(current) if t > current => max_time = Some(t),
                None => max_time = Some(t),
                _ => {}
            }
        }
    }
    match (min_time, max_time) {
        (Some(start), Some(end)) => Some((start, end)),
        _ => None,
    }
}

fn map_timeframe_to_interval(tf: &str) -> Option<&'static str> {
    let t = tf.trim();
    match t {
        "1" => Some("1m"),
        "3" => Some("3m"),
        "5" => Some("5m"),
        "15" => Some("15m"),
        "30" => Some("30m"),
        "60" => Some("1h"),
        "120" => Some("2h"),
        "240" => Some("4h"),
        "480" => Some("8h"),
        "720" => Some("12h"),
        "1D" | "1d" => Some("1d"),
        "1W" | "1w" => Some("1w"),
        "1M" => Some("1M"),
        "3M" => Some("3M"),
        _ => shared::markets::ALL_OHLC_INTERVALS
            .iter()
            .find(|&&interval| interval == t)
            .copied(),
    }
}

/// True when `interval` appears in `list` (trimmed match).
fn interval_in_precompute_list(list: &[String], interval: &str) -> bool {
    list.iter().any(|s| s.trim() == interval)
}

const fn precompute_any_current_value(config: &PrecomputeConfigDto) -> bool {
    config.intervals.candles_current_value()
        || config.intervals.macd_current_value()
        || config.intervals.rsi_current_value()
        || config.intervals.mfi_current_value()
        || config.intervals.volume_current_value()
}

const fn precompute_has_interval_chips(config: &PrecomputeConfigDto) -> bool {
    let iv = &config.intervals;
    !iv.candles.is_empty()
        || !iv.macd.is_empty()
        || !iv.rsi.is_empty()
        || !iv.mfi.is_empty()
        || !iv.volume.is_empty()
        || precompute_any_current_value(config)
}

/// True when precomputed JSON includes interval chips so chat need not attach tool definitions.
const fn precompute_supersedes_chat_tools(config: Option<&PrecomputeConfigDto>) -> bool {
    match config {
        Some(cfg) => precompute_has_interval_chips(cfg),
        None => false,
    }
}

fn chat_tools_skip_reason(
    mcp_client: bool,
    provider: &str,
    chat_model: &str,
    precompute_config: Option<&PrecomputeConfigDto>,
) -> Option<&'static str> {
    if !mcp_client {
        return None;
    }
    if open_trading_llm::model_supports_local_tools(provider, chat_model)
        && !precompute_supersedes_chat_tools(precompute_config)
    {
        return None;
    }
    if !open_trading_llm::model_supports_local_tools(provider, chat_model) {
        Some("model_catalog_tools_false")
    } else if precompute_supersedes_chat_tools(precompute_config) {
        Some("precompute_sufficient")
    } else {
        None
    }
}

fn latest_ohlc_bar(values: &[serde_json::Value]) -> Option<serde_json::Value> {
    values.last().cloned()
}

fn truncate_macd_to_current(value: &serde_json::Value) -> Option<serde_json::Value> {
    let point = value.as_array()?.last()?;
    let obj = point.as_object()?;
    Some(serde_json::json!({
        "macd": obj.get("macd").cloned().unwrap_or(serde_json::Value::Null),
        "signal": obj.get("signal").cloned().unwrap_or(serde_json::Value::Null),
        "hist": obj.get("hist").cloned().unwrap_or(serde_json::Value::Null),
    }))
}

fn truncate_rsi_to_current(value: &serde_json::Value) -> Option<serde_json::Value> {
    let point = value.as_array()?.last()?;
    let rsi = point.get("rsi")?.clone();
    Some(rsi)
}

fn truncate_mfi_to_current(value: &serde_json::Value) -> Option<serde_json::Value> {
    let point = value.as_array()?.last()?;
    let mfi = point.get("mfi")?.clone();
    Some(mfi)
}

fn truncate_volume_to_current(value: &serde_json::Value) -> Option<serde_json::Value> {
    let point = value.as_array()?.last()?;
    let obj = point.as_object()?;
    let mut out = serde_json::Map::new();
    if let Some(t) = obj.get("open_time") {
        out.insert("open_time".to_string(), t.clone());
    }
    if let Some(v) = obj.get("volume") {
        out.insert("volume".to_string(), v.clone());
    }
    if out.is_empty() {
        None
    } else {
        Some(serde_json::Value::Object(out))
    }
}

fn format_current_value_indicator_block(
    block: &serde_json::Value,
    config: &PrecomputeConfigDto,
) -> Option<serde_json::Value> {
    let obj = block.as_object()?;
    let mut out = serde_json::Map::new();
    if config.intervals.macd_current_value()
        && let Some(v) = obj.get("macd")
        && let Some(current) = truncate_macd_to_current(v)
    {
        out.insert("macd".to_string(), current);
    }
    if config.intervals.rsi_current_value()
        && let Some(v) = obj.get("rsi")
        && let Some(current) = truncate_rsi_to_current(v)
    {
        out.insert("rsi".to_string(), current);
    }
    if config.intervals.mfi_current_value()
        && let Some(v) = obj.get("mfi")
        && let Some(current) = truncate_mfi_to_current(v)
    {
        out.insert("mfi".to_string(), current);
    }
    if config.intervals.volume_current_value()
        && let Some(v) = obj.get("volume")
        && let Some(current) = truncate_volume_to_current(v)
    {
        out.insert("volume".to_string(), current);
    }
    if out.is_empty() {
        None
    } else {
        Some(serde_json::Value::Object(out))
    }
}

/// Keeps only indicator keys for which the interval is in the config's corresponding chip list.
fn filter_indicator_block_by_config(
    block: &serde_json::Value,
    interval: &str,
    config: &PrecomputeConfigDto,
) -> Option<serde_json::Value> {
    let obj = block.as_object()?;
    let mut out = serde_json::Map::new();
    if interval_in_precompute_list(&config.intervals.macd, interval)
        && let Some(v) = obj.get("macd")
    {
        out.insert("macd".to_string(), v.clone());
    }
    if interval_in_precompute_list(&config.intervals.rsi, interval)
        && let Some(v) = obj.get("rsi")
    {
        out.insert("rsi".to_string(), v.clone());
    }
    if interval_in_precompute_list(&config.intervals.mfi, interval)
        && let Some(v) = obj.get("mfi")
    {
        out.insert("mfi".to_string(), v.clone());
    }
    if interval_in_precompute_list(&config.intervals.volume, interval)
        && let Some(v) = obj.get("volume")
    {
        out.insert("volume".to_string(), v.clone());
    }
    if out.is_empty() {
        None
    } else {
        Some(serde_json::Value::Object(out))
    }
}

fn precomputed_ohlc_fetch_limit(
    interval: &str,
    precompute_config: Option<&PrecomputeConfigDto>,
) -> Option<u16> {
    if interval == "1d" && precompute_config.is_none_or(|c| c.blocks.core.include_performance_panel)
    {
        return Some(shared::markets::OHLC_1D_LIMIT_FOR_PERFORMANCE);
    }
    None
}

/// Intervals to fetch for OHLC/indicators: union of chip selections only.
fn effective_candle_intervals(config: Option<&PrecomputeConfigDto>) -> Vec<&'static str> {
    let all = shared::markets::ALL_OHLC_INTERVALS;
    config.map_or_else(
        || all.to_vec(),
        |cfg| {
            let mut allowed: std::collections::HashSet<std::string::String> = cfg
                .intervals
                .candles
                .iter()
                .map(|s| s.trim().to_string())
                .collect();
            for s in &cfg.intervals.macd {
                allowed.insert(s.trim().to_string());
            }
            for s in &cfg.intervals.rsi {
                allowed.insert(s.trim().to_string());
            }
            for s in &cfg.intervals.mfi {
                allowed.insert(s.trim().to_string());
            }
            for s in &cfg.intervals.volume {
                allowed.insert(s.trim().to_string());
            }
            all.iter()
                .filter(|i| allowed.contains(**i))
                .copied()
                .collect()
        },
    )
}

fn parse_ohlcv(values: &[serde_json::Value]) -> Vec<Ohlcv> {
    values
        .iter()
        .filter_map(|v| {
            let open = v.get("open")?.as_f64()?;
            let high = v.get("high")?.as_f64()?;
            let low = v.get("low")?.as_f64()?;
            let close = v.get("close")?.as_f64()?;
            let volume = v.get("volume")?.as_f64()?;
            Some(Ohlcv::new(open, high, low, close, volume))
        })
        .collect()
}

fn should_compute_indicators_for_interval(interval: &str) -> bool {
    matches!(interval, "1h" | "4h" | "1d")
}

fn indicator_block_for_values(values: &[serde_json::Value]) -> Option<serde_json::Value> {
    let ohlcv = parse_ohlcv(values);
    if ohlcv.is_empty() {
        return None;
    }
    let closes: Vec<f64> = ohlcv.iter().map(|c| c.close).collect();

    let macd_series = macd(&closes, 12, 26, 9);
    let rsi_series = rsi(&closes, 14);
    let mfi_series = mfi(&ohlcv, 14);

    let mut out = serde_json::Map::new();

    if !macd_series.is_empty() {
        let macd_json: Vec<serde_json::Value> = macd_series
            .iter()
            .enumerate()
            .map(|(index, point)| {
                serde_json::json!({
                    "index": index,
                    "macd": point.macd,
                    "signal": point.signal,
                    "hist": point.histogram,
                })
            })
            .collect();
        out.insert("macd".to_string(), serde_json::Value::Array(macd_json));
    }

    if !rsi_series.is_empty() {
        let rsi_json: Vec<serde_json::Value> = rsi_series
            .iter()
            .enumerate()
            .map(|(index, value)| serde_json::json!({ "index": index, "rsi": value }))
            .collect();
        out.insert("rsi".to_string(), serde_json::Value::Array(rsi_json));
    }

    if !mfi_series.is_empty() {
        let mfi_json: Vec<serde_json::Value> = mfi_series
            .iter()
            .enumerate()
            .map(|(index, value)| serde_json::json!({ "index": index, "mfi": value }))
            .collect();
        out.insert("mfi".to_string(), serde_json::Value::Array(mfi_json));
    }

    let volume_json: Vec<serde_json::Value> = values
        .iter()
        .enumerate()
        .filter_map(|(index, v)| {
            let volume = v.get("volume")?.as_f64()?;
            let open_time = v.get("open_time").and_then(|x| {
                x.as_i64()
                    .or_else(|| x.as_u64().and_then(|u| i64::try_from(u).ok()))
            });
            Some(open_time.map_or_else(
                || {
                    serde_json::json!({
                        "index": index,
                        "volume": volume,
                    })
                },
                |t| {
                    serde_json::json!({
                        "index": index,
                        "open_time": t,
                        "volume": volume,
                    })
                },
            ))
        })
        .collect();
    if !volume_json.is_empty() {
        out.insert("volume".to_string(), serde_json::Value::Array(volume_json));
    }

    if out.is_empty() {
        None
    } else {
        Some(serde_json::Value::Object(out))
    }
}

fn performance_summary_json(window: &[Ohlcv]) -> Option<serde_json::Value> {
    window_summary(window).map(|s| {
        serde_json::json!({
            "start_price": s.start_price,
            "end_price": s.end_price,
            "change_abs": s.change_abs,
            "change_pct": format!("{:.2}%", s.change_pct),
            "high_price": s.high_price,
            "low_price": s.low_price,
            "volume_sum": s.volume_sum,
        })
    })
}

/// Builds the performance block (1D, 1W, 1M, 3M, 6M, 1Y %) from daily closes.
///
/// Returned as an ordered array because JSON object key order is not stable in our serialization.
fn performance_block_from_closes(closes: &[f64]) -> Option<serde_json::Value> {
    if closes.is_empty() {
        return None;
    }
    let periods = open_trading_indicators::compute_period_returns(closes);
    let fmt = |v: Option<f64>| v.map_or_else(|| "—".to_string(), |x| format!("{x:.2}%"));
    Some(serde_json::Value::Array(vec![
        serde_json::json!({ "timeframe": "1D", "pct": fmt(periods.one_d) }),
        serde_json::json!({ "timeframe": "1W", "pct": fmt(periods.one_w) }),
        serde_json::json!({ "timeframe": "1M", "pct": fmt(periods.one_m) }),
        serde_json::json!({ "timeframe": "3M", "pct": fmt(periods.three_m) }),
        serde_json::json!({ "timeframe": "6M", "pct": fmt(periods.six_m) }),
        serde_json::json!({ "timeframe": "1Y", "pct": fmt(periods.one_y) }),
    ]))
}

/// Chat synthesis input estimate: serialized HTTP body (messages + filtered MCP `tools[]`).
async fn estimate_chat_synthesis_input_tokens(
    chat_model: &str,
    messages: &[open_trading_llm::LlmMessage],
    provider: &open_trading_llm::LlmProvider,
    mcp_client: Option<&std::sync::Arc<open_trading_llm::McpClient>>,
    exchange_feeds: &LlmExchangeFeedState,
    request_plan: bool,
    precompute_config: Option<&PrecomputeConfigDto>,
) -> open_trading_llm::InputTokenEstimate {
    let mcp_client_enabled = mcp_client.is_some();
    let use_mcp_tools = mcp_client_enabled
        && chat_tools_skip_reason(
            mcp_client_enabled,
            provider.as_str(),
            chat_model,
            precompute_config,
        )
        .is_none();
    if !use_mcp_tools {
        return open_trading_llm::estimate_chat_request_input_tokens(chat_model, messages, None);
    }
    let Some(client) = mcp_client else {
        return open_trading_llm::estimate_chat_request_input_tokens(chat_model, messages, None);
    };
    let chat_tools = ChatToolProvider {
        inner: ApiToolProvider {
            exchange_feeds: exchange_feeds.clone(),
            inner: client.clone(),
        },
        allow_compute_plan_levels: request_plan && !finance_plan_ready(messages),
        sentiment_hint: None,
    };
    match chat_tools.list_tools().await {
        Ok(tools) if !tools.is_empty() => {
            open_trading_llm::estimate_chat_request_input_tokens(chat_model, messages, Some(&tools))
        }
        _ => open_trading_llm::estimate_chat_request_input_tokens(chat_model, messages, None),
    }
}

fn write_chat_llm_logs(
    provider: &str,
    model: &str,
    messages: &[open_trading_llm::LlmMessage],
    precomputed_data: Option<&serde_json::Value>,
    estimate: &open_trading_llm::InputTokenEstimate,
) {
    ensure_llm_log_dir();
    let provider_str = provider.to_string();

    // DATA file: only precomputed market data (no prompt text).
    if let Some(pre) = precomputed_data {
        let pretty = serde_json::to_string_pretty(pre).unwrap_or_else(|_| "null".to_string());
        let mut data = String::new();
        let now = Utc::now().to_rfc3339();
        let _ = writeln!(&mut data, "provider: {provider_str}");
        let _ = writeln!(&mut data, "model: {model}");
        let _ = writeln!(&mut data, "timestamp: {now}");
        let _ = writeln!(&mut data, "{pretty}");

        let _ = fs::remove_file(CHAT_LLM_DATA_PATH);
        if let Err(e) = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(CHAT_LLM_DATA_PATH)
            .and_then(|mut f| f.write_all(data.as_bytes()))
        {
            warn!(error = %e, "Failed to write chat_llm_data.txt");
        }
    }

    // PROMPT file: all chat messages with explicit roles, in order.
    let mut prompt = String::new();
    let now = Utc::now().to_rfc3339();
    let _ = writeln!(&mut prompt, "provider: {provider_str}");
    let _ = writeln!(&mut prompt, "model: {model}");
    let _ = writeln!(&mut prompt, "timestamp: {now}");
    open_trading_llm::append_token_estimate_log_block(
        &mut prompt,
        estimate,
        &provider_str,
        None,
        None,
    );
    for m in messages {
        let role_label = match m.role {
            open_trading_llm::LlmRole::System => "SYSTEM",
            open_trading_llm::LlmRole::User => "USER",
            open_trading_llm::LlmRole::Assistant => "ASSISTANT",
            open_trading_llm::LlmRole::Tool => "TOOL",
        };
        let _ = writeln!(&mut prompt, "=== {role_label} ===");
        let _ = writeln!(&mut prompt, "{}\n", m.content);
    }
    if let Err(e) = fs::write(CHAT_LLM_PROMPT_PATH, prompt) {
        warn!(error = %e, "Failed to write chat_llm_prompt.txt");
    }
    info!(
        step = "chat_llm_logs_written",
        provider = ?provider,
        model = %model,
        prompt_path = CHAT_LLM_PROMPT_PATH,
        has_data_file = precomputed_data.is_some(),
        estimated_total_input_tokens = estimate.total_tokens,
        "llm_workflow"
    );
}

fn write_finance_llm_logs(
    provider: &str,
    finance_model: &str,
    precomputed_data: Option<&serde_json::Value>,
    finance_user_content: &str,
) {
    ensure_llm_log_dir();
    let system = finance_engine_system_prompt();
    let messages = [
        open_trading_llm::LlmMessage::system(system),
        open_trading_llm::LlmMessage::user(finance_user_content),
    ];
    let estimate = open_trading_llm::estimate_messages_input_tokens(finance_model, &messages);

    if let Some(pre) = precomputed_data {
        let pretty = serde_json::to_string_pretty(pre).unwrap_or_else(|_| "null".to_string());
        let mut data = String::new();
        let now = Utc::now().to_rfc3339();
        let _ = writeln!(&mut data, "model: {finance_model}");
        let _ = writeln!(&mut data, "timestamp: {now}");
        let _ = writeln!(&mut data, "{pretty}");

        let _ = fs::remove_file(FINANCE_LLM_DATA_PATH);
        if let Err(e) = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(FINANCE_LLM_DATA_PATH)
            .and_then(|mut f| f.write_all(data.as_bytes()))
        {
            warn!(error = %e, "Failed to write finance_llm_data.txt");
        }
    }

    let mut prompt = String::new();
    let now = Utc::now().to_rfc3339();
    let _ = writeln!(&mut prompt, "provider: {provider}");
    let _ = writeln!(&mut prompt, "model: {finance_model}");
    let _ = writeln!(&mut prompt, "timestamp: {now}");
    open_trading_llm::append_token_estimate_log_block(&mut prompt, &estimate, provider, None, None);
    let _ = writeln!(&mut prompt, "=== SYSTEM ===");
    let _ = writeln!(&mut prompt, "{system}\n");
    let _ = writeln!(&mut prompt, "=== USER ===");
    let _ = writeln!(&mut prompt, "{finance_user_content}\n");
    if let Err(e) = fs::write(FINANCE_LLM_PROMPT_PATH, prompt) {
        warn!(error = %e, "Failed to write finance_llm_prompt.txt");
    }
    info!(
        step = "finance_llm_logs_written",
        provider = %provider,
        model = %finance_model,
        prompt_path = FINANCE_LLM_PROMPT_PATH,
        estimated_total_input_tokens = estimate.total_tokens,
        "llm_workflow"
    );
}

/// Writes the finance model response (summary + optional plans) to llm-logs for debugging, like vision summary.
fn write_finance_llm_summary(finance_model: &str, summary_content: &str) {
    ensure_llm_log_dir();
    let now = Utc::now().to_rfc3339();
    let mut out = String::new();
    let _ = writeln!(&mut out, "model: {finance_model}");
    let _ = writeln!(&mut out, "timestamp: {now}");
    let _ = writeln!(&mut out, "---");
    let _ = writeln!(&mut out, "{summary_content}\n");
    if let Err(e) = fs::write(FINANCE_LLM_SUMMARY_PATH, out) {
        warn!(error = %e, "Failed to write finance_llm_summary.txt");
    } else {
        info!(
            step = "finance_llm_summary_written",
            model = %finance_model,
            summary_path = FINANCE_LLM_SUMMARY_PATH,
            "llm_workflow"
        );
    }
}

#[derive(Copy, Clone)]
struct VisionLlmLogParams<'a> {
    provider: &'a str,
    vision_model: &'a str,
    prompt_content: &'a str,
    summary_file_content: &'a str,
    token_messages: &'a [open_trading_llm::LlmMessage],
    received_image_count: usize,
    received_context: Option<(Option<&'a str>, Option<&'a str>, Option<u64>)>,
    received_entries: Option<&'a [crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
}

fn write_vision_llm_logs(params: VisionLlmLogParams<'_>) {
    let VisionLlmLogParams {
        provider,
        vision_model,
        prompt_content,
        summary_file_content,
        token_messages,
        received_image_count,
        received_context,
        received_entries,
    } = params;
    ensure_llm_log_dir();
    let now = Utc::now().to_rfc3339();
    let estimate = open_trading_llm::estimate_messages_input_tokens(vision_model, token_messages);

    let mut prompt = String::new();
    let _ = writeln!(&mut prompt, "provider: {provider}");
    let _ = writeln!(&mut prompt, "model: {vision_model}");
    let _ = writeln!(&mut prompt, "timestamp: {now}");
    open_trading_llm::append_token_estimate_log_block(
        &mut prompt,
        &estimate,
        provider,
        None,
        Some(vision_summary_system_prompt().len()),
    );
    let _ = writeln!(&mut prompt, "{prompt_content}\n");
    if let Err(e) = fs::write(VISION_LLM_PROMPT_PATH, prompt) {
        warn!(error = %e, "Failed to write vision_llm_prompt.txt");
    }

    let mut summary_file = String::new();
    let _ = writeln!(&mut summary_file, "model: {vision_model}");
    let _ = writeln!(&mut summary_file, "timestamp: {now}");
    let _ = writeln!(
        &mut summary_file,
        "received_image_count: {received_image_count}"
    );
    if let Some((symbol, timeframe_raw, exchange_id)) = received_context {
        let _ = writeln!(&mut summary_file, "received_context:");
        if let Some(s) = symbol.filter(|x| !x.trim().is_empty()) {
            let _ = writeln!(&mut summary_file, "  symbol: {s}");
        }
        if let Some(eid) = exchange_id {
            let _ = writeln!(&mut summary_file, "  exchange_id: {eid}");
            let exchange_label =
                Exchange::from_id(eid).map_or_else(|| eid.to_string(), |ex| ex.label().to_string());
            let _ = writeln!(&mut summary_file, "  exchange: {exchange_label}");
        }
        if let Some(t) = timeframe_raw.filter(|x| !x.trim().is_empty()) {
            let tf = format_timeframe_for_vision(t);
            if !tf.is_empty() {
                let _ = writeln!(&mut summary_file, "  timeframe: {tf}");
            }
        }
    }
    if let Some(entries) = received_entries {
        let _ = writeln!(
            &mut summary_file,
            "received_entries (index, label, origin, symbol, exchange_id, exchange, timeframe):"
        );
        for e in entries {
            let (exchange_id_str, exchange_label_str) = e.exchange_id.map_or_else(
                || (String::new(), String::new()),
                |id| {
                    let label = Exchange::from_id(id)
                        .map_or_else(|| id.to_string(), |ex| ex.label().to_string());
                    (id.to_string(), label)
                },
            );
            let tf_display = e
                .timeframe
                .as_deref()
                .map_or(String::new(), format_timeframe_for_vision);
            let _ = writeln!(
                &mut summary_file,
                "  {}: label={} origin={} symbol={} exchange_id={} exchange={} timeframe={}",
                e.index,
                e.label,
                e.origin,
                e.symbol.as_deref().unwrap_or(""),
                exchange_id_str,
                exchange_label_str,
                tf_display
            );
        }
        let _ = writeln!(&mut summary_file, "---");
    }
    let _ = writeln!(&mut summary_file, "{summary_file_content}\n");
    if let Err(e) = fs::write(VISION_LLM_SUMMARY_PATH, summary_file) {
        warn!(error = %e, "Failed to write vision_llm_summary.txt");
    }
    info!(
        step = "vision_llm_logs_written",
        provider = %provider,
        vision_model = %vision_model,
        prompt_path = VISION_LLM_PROMPT_PATH,
        summary_path = VISION_LLM_SUMMARY_PATH,
        estimated_total_input_tokens = estimate.total_tokens,
        "llm_workflow"
    );
}

struct PatternVisionLlmLogParams<'a> {
    provider: &'a str,
    vision_model: &'a str,
    system_content: &'a str,
    user_content: &'a str,
    raw_content: &'a str,
    images: &'a [String],
    parse_ok: bool,
    pattern_count: usize,
    received_image_count: usize,
    parse_error: Option<&'a str>,
    extracted_json: Option<&'a str>,
}

fn write_pattern_vision_llm_logs(params: &PatternVisionLlmLogParams<'_>) {
    let PatternVisionLlmLogParams {
        provider,
        vision_model,
        system_content,
        user_content,
        raw_content,
        images,
        parse_ok,
        pattern_count,
        received_image_count,
        parse_error,
        extracted_json,
    } = params;
    ensure_llm_log_dir();
    let now = Utc::now().to_rfc3339();
    let messages = [
        open_trading_llm::LlmMessage::system(*system_content),
        open_trading_llm::LlmMessage::user_with_images(*user_content, images.to_vec()),
    ];
    let estimate = open_trading_llm::estimate_messages_input_tokens(vision_model, &messages);

    let mut prompt = String::new();
    let _ = writeln!(&mut prompt, "provider: {provider}");
    let _ = writeln!(&mut prompt, "model: {vision_model}");
    let _ = writeln!(&mut prompt, "timestamp: {now}");
    open_trading_llm::append_token_estimate_log_block(
        &mut prompt,
        &estimate,
        provider,
        None,
        Some(system_content.len()),
    );
    let _ = writeln!(&mut prompt, "=== SYSTEM ===");
    let _ = writeln!(&mut prompt, "{system_content}\n");
    let _ = writeln!(
        &mut prompt,
        "=== USER (with {received_image_count} image(s)) ==="
    );
    let _ = writeln!(&mut prompt, "{user_content}\n");
    if let Err(e) = fs::write(PATTERN_VISION_LLM_PROMPT_PATH, prompt) {
        warn!(error = %e, "Failed to write pattern_vision_llm_prompt.txt");
    }

    let mut raw_file = String::new();
    let _ = writeln!(&mut raw_file, "model: {vision_model}");
    let _ = writeln!(&mut raw_file, "timestamp: {now}");
    let _ = writeln!(
        &mut raw_file,
        "received_image_count: {received_image_count}"
    );
    let _ = writeln!(&mut raw_file, "parse_ok: {parse_ok}");
    let _ = writeln!(&mut raw_file, "pattern_count: {pattern_count}");
    if let Some(err) = parse_error {
        let _ = writeln!(&mut raw_file, "parse_error: {err}");
    }
    if let Some(json) = extracted_json {
        let _ = writeln!(&mut raw_file, "--- extracted_json ---");
        let _ = writeln!(&mut raw_file, "{json}");
    }
    let _ = writeln!(&mut raw_file, "--- model_output ---");
    let _ = writeln!(&mut raw_file, "{raw_content}\n");
    if let Err(e) = fs::write(PATTERN_VISION_LLM_RAW_PATH, raw_file) {
        warn!(error = %e, "Failed to write pattern_vision_llm_raw.txt");
    }
    info!(
        step = "pattern_vision_llm_logs_written",
        provider = %provider,
        vision_model = %vision_model,
        prompt_path = PATTERN_VISION_LLM_PROMPT_PATH,
        raw_path = PATTERN_VISION_LLM_RAW_PATH,
        parse_ok,
        pattern_count,
        estimated_total_input_tokens = estimate.total_tokens,
        "llm_workflow"
    );
}

/// Parameters for running the vision step (batched calls, context). Labels from `screenshot_image_entries`; images and entries used in strict order by index.
struct VisionStepParams<'a> {
    screenshot_images: Option<Vec<String>>,
    screenshot_image_entries: Option<Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>>,
    context_symbol: Option<&'a str>,
    context_timeframe: Option<&'a str>,
    context_exchange_id: Option<u64>,
    router: &'a open_trading_llm::LlmRouter,
    provider: open_trading_llm::LlmProvider,
    vision_model: &'a str,
}

/// When screenshots and vision model are set, calls vision LLM in batches and appends combined summary to last user message; returns updated `screenshot_images` (None on success).
const VISION_MAX_IMAGES: usize = 2;

/// Converts frontend timeframe (toolbar value e.g. "240", "1D") to a short label for the vision context (e.g. "4h", "1d").
fn format_timeframe_for_vision(tf: &str) -> String {
    let t = tf.trim();
    if t.is_empty() {
        return String::new();
    }
    let out: &str = match t {
        "1" => "1m",
        "3" => "3m",
        "5" => "5m",
        "15" => "15m",
        "30" => "30m",
        "60" => "1h",
        "120" => "2h",
        "240" => "4h",
        "480" => "8h",
        "720" => "12h",
        "1D" | "1d" => "1d",
        "1W" | "1w" => "1w",
        "1M" => "1M",
        "3M" => "3M",
        _ => t,
    };
    out.to_string()
}

fn vision_context_line(
    context_symbol: Option<&str>,
    context_timeframe: Option<&str>,
    context_exchange_id: Option<u64>,
) -> String {
    let sym = context_symbol.map_or("", str::trim);
    let has_sym = !sym.is_empty();
    let exchange_label = context_exchange_id.and_then(Exchange::from_id).map_or_else(
        || context_exchange_id.map_or_else(String::new, |eid| eid.to_string()),
        |ex| ex.label().to_string(),
    );
    let has_exchange = context_exchange_id.is_some();
    let tf = context_timeframe.map_or(String::new(), |s| format_timeframe_for_vision(s.trim()));
    let has_tf = !tf.is_empty();
    if has_sym || has_exchange || has_tf {
        let mut s = String::new();
        if has_sym {
            let _ = FmtWrite::write_fmt(&mut s, std::format_args!("Asset (symbol): {sym}. "));
        }
        if has_exchange {
            let eid = context_exchange_id.unwrap_or(0);
            let _ = FmtWrite::write_fmt(
                &mut s,
                std::format_args!("Exchange: {exchange_label}. exchange_id: {eid}. "),
            );
        }
        if has_tf {
            let _ = FmtWrite::write_fmt(&mut s, std::format_args!("Timeframe: {tf}."));
        }
        format!("[Context: {s}]\n\n")
    } else {
        "No specific asset or exchange was provided; describe what each image shows.\n\n"
            .to_string()
    }
}

/// Parameters for one vision batch; `global_start_index` makes multi-batch output use Image 1..N across all batches.
struct VisionBatchParams<'a> {
    chunk: &'a [String],
    context_block: &'a str,
    chunk_labels: Option<Vec<&'a str>>,
    global_start_index: usize,
    total_images: usize,
}

/// Runs one vision API call for a chunk; returns (`prompt_for_log`, summary). Uses `VisionBatchParams.global_start_index` for global numbering (e.g. batch 2 of 9 images → Image 4, 5, 6).
async fn run_vision_batch(
    router: &open_trading_llm::LlmRouter,
    provider: &str,
    vision_model: &str,
    params: VisionBatchParams<'_>,
) -> Result<
    (
        String,
        String,
        Vec<open_trading_llm::LlmMessage>,
        Option<u32>,
    ),
    open_trading_llm::LlmError,
> {
    let VisionBatchParams {
        chunk,
        context_block,
        chunk_labels,
        global_start_index,
        total_images,
    } = params;
    let n = chunk.len();
    let indices_1based: Vec<usize> = (0..n).map(|i| global_start_index + i + 1).collect();
    let labels_line = chunk_labels.as_ref().map_or_else(String::new, |lbls| {
        let parts: Vec<String> = lbls
            .iter()
            .zip(indices_1based.iter())
            .map(|(l, &k)| {
                let origin = if l.contains("from data") {
                    "from data"
                } else {
                    "in view"
                };
                format!("Image {k}: label = \"{l}\" (Origin: {origin}).")
            })
            .collect();
        format!("{}\n\n", parts.join(" "))
    });
    let index_list: String = indices_1based
        .iter()
        .map(|k| format!("Image {k}"))
        .collect::<Vec<_>>()
        .join(", ");
    let headers_list: String = chunk_labels.as_ref().map_or_else(
        || {
            indices_1based
                .iter()
                .map(|k| format!("\"Image {k}:\""))
                .collect::<Vec<_>>()
                .join(", ")
        },
        |lbls| {
            lbls.iter()
                .zip(indices_1based.iter())
                .map(|(l, &k)| format!("\"Image {k} ({l}):\""))
                .collect::<Vec<_>>()
                .join(", ")
        },
    );
    let batch_context = if total_images > n {
        format!("This batch is images {index_list} of {total_images} total. ")
    } else {
        String::new()
    };
    let instruction = format!(
        "You are analyzing exactly {n} image(s). {batch_context}\
         The images in this batch are {index_list}. Use exactly these indices in your response; do not use Image 1, Image 2, ... if this batch is not the first. \
         We give you the exact label for each image below. You MUST use that exact label in your section header—do not change it. The label is authoritative. \
         Your response MUST contain exactly {n} complete blocks, one per image, in this order: {index_list}. \
         Start each block with the header {headers_list} (copy the label exactly).\n\n\
         For EACH image output this structure, then a blank line, then the next image:\n\
         (1) Header line: Image N (exact label we give).\n\
         (2) On separate lines: **Symbol:**, **Exchange:**, **exchange_id:**, **Origin:** (exactly \"in view\" or \"from data\" from the label), **Indicator:**, **Numeric Value:** (read from value labels in color on the right, Y-axis; X-axis is datetime span), **Overbought/Oversold Zone:**, **Trend:**, **Crossover:** (describe or N/A—not \"None\"), **Timeframe:**.\n\
         (3) **Analysis:** then exactly 3 lines of plain-text financial analysis for that image only. From a financial indicator point of view, you are a trading analyst—make a real financial analysis of the indicator and trend.\n\
         (4) A blank line before the next image.\n\n\
         Do not merge two images into one paragraph. Do not skip the structured lines or the 3 analysis lines for any image. You are receiving the images: never write \"not visible\", \"not present\", or \"cannot be analyzed\"—describe what you see (e.g. CMF at 0.02, line above zero)."
    );
    let user_content = format!("{context_block}{labels_line}{instruction}");
    let system_prompt = vision_summary_system_prompt();
    let prompt_for_log =
        format!("SYSTEM:\n{system_prompt}\n\nUSER (with {n} image(s)):\n{user_content}");
    let vision_system = open_trading_llm::LlmMessage::system(system_prompt);
    let vision_user = open_trading_llm::LlmMessage::user_with_images(&user_content, chunk.to_vec());
    let vision_messages = vec![vision_system.clone(), vision_user.clone()];
    let response = router
        .chat(provider, &vision_messages, None, vision_model)
        .await?;
    let summary = response.message.content.trim().to_string();
    let usage_prompt_tokens = response.usage.map(|u| u.prompt_tokens);
    Ok((
        prompt_for_log,
        summary,
        vision_messages,
        usage_prompt_tokens,
    ))
}

/// Runs all vision batches and returns combined prompt and summary, or an error message.
async fn run_vision_batches(
    imgs: &[String],
    labels_slice: Option<&[String]>,
    context_block: &str,
    vision_model: &str,
    router: &open_trading_llm::LlmRouter,
    provider: &str,
) -> Result<
    (
        String,
        String,
        Vec<open_trading_llm::LlmMessage>,
        Option<u32>,
    ),
    String,
> {
    let total_images = imgs.len();
    let chunks: Vec<_> = imgs.chunks(VISION_MAX_IMAGES).collect();
    let mut combined_summary = String::new();
    let mut combined_prompt = String::new();
    let mut peak_token_messages: Vec<open_trading_llm::LlmMessage> = Vec::new();
    let mut peak_tokens = 0u32;
    let mut total_usage_prompt_tokens = 0u32;
    let mut saw_usage = false;
    for (batch_index, chunk) in chunks.iter().enumerate() {
        let n = chunk.len();
        let start = batch_index * VISION_MAX_IMAGES;
        let batch_labels: Vec<&str> = labels_slice.map_or_default(|labels| {
            labels[start..start + n]
                .iter()
                .map(String::as_str)
                .collect()
        });
        info!(
            step = "vision_llm_calling",
            vision_model = %vision_model,
            total_images,
            batch_index,
            batch_size = n,
            batch_start_index = start,
            batch_labels = ?batch_labels,
            batch_image_base64_lengths = ?chunk.iter().map(String::len).collect::<Vec<_>>(),
            provider = ?provider,
            "llm_workflow"
        );
        let chunk_labels: Option<Vec<&str>> = labels_slice.map(|labels| {
            labels[start..start + n]
                .iter()
                .map(String::as_str)
                .collect()
        });
        let global_start_index = batch_index * VISION_MAX_IMAGES;
        match run_vision_batch(
            router,
            provider,
            vision_model,
            VisionBatchParams {
                chunk,
                context_block,
                chunk_labels,
                global_start_index,
                total_images,
            },
        )
        .await
        {
            Ok((prompt_for_log, summary, batch_messages, batch_usage)) => {
                let batch_estimate =
                    open_trading_llm::estimate_messages_input_tokens(vision_model, &batch_messages);
                if batch_estimate.total_tokens >= peak_tokens {
                    peak_tokens = batch_estimate.total_tokens;
                    peak_token_messages = batch_messages;
                }
                if let Some(usage) = batch_usage {
                    saw_usage = true;
                    total_usage_prompt_tokens = total_usage_prompt_tokens.saturating_add(usage);
                }
                if !combined_prompt.is_empty() {
                    combined_prompt.push_str("\n\n--- Next batch ---\n\n");
                }
                combined_prompt.push_str(&prompt_for_log);
                if !combined_summary.is_empty() {
                    combined_summary.push_str("\n\n");
                }
                combined_summary.push_str(&summary);
            }
            Err(e) => {
                warn!(
                    error = %llm_error_log_display(&e),
                    step = "vision_batch_failed",
                    "Vision model batch call failed"
                );
                return Err(llm_error_display(&e));
            }
        }
    }
    Ok((
        combined_prompt,
        combined_summary,
        peak_token_messages,
        saw_usage.then_some(total_usage_prompt_tokens),
    ))
}

fn pattern_vision_labels_line(labels: Option<&[String]>) -> String {
    labels.map_or_else(String::new, |lbls| {
        let parts: Vec<String> = lbls
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let k = i + 1;
                let origin = if l.contains("from data") {
                    "from data"
                } else {
                    "in view"
                };
                format!("Image {k}: label = \"{l}\" (Origin: {origin}).")
            })
            .collect();
        format!("{}\n\n", parts.join(" "))
    })
}

fn pattern_vision_bar_count(
    ctx: Option<&crate::routes::handlers::llm::LlmChatContext>,
) -> Option<u32> {
    ctx.and_then(|c| c.chart_viewport.as_ref())
        .and_then(|v| v.bar_count)
}

struct PatternVisionUserContentParams<'a> {
    image_count: usize,
    index_list: &'a str,
    labels_line: &'a str,
    finance_candidates: &'a [PatternCandidate],
    finance_plan: Option<&'a PlanPayload>,
    context_symbol: Option<&'a str>,
    context_timeframe: Option<&'a str>,
    context_exchange_id: Option<u64>,
    chart_viewport: Option<&'a crate::routes::handlers::llm::ChartViewportDto>,
}

fn build_pattern_vision_user_content(p: &PatternVisionUserContentParams<'_>) -> String {
    let context_block =
        vision_context_line(p.context_symbol, p.context_timeframe, p.context_exchange_id);
    let bar_index_block = p.chart_viewport.and_then(|viewport| {
        let count = viewport.bar_count? as usize;
        if count == 0 {
            return None;
        }
        let max_index = count.saturating_sub(1);
        let offset = viewport.bar_offset.unwrap_or(0);
        let last_candle = viewport
            .last_candle_index
            .map_or(max_index, |value| value as usize)
            .min(max_index);
        let mut block = format!(
            "\n\nVisible bars in the chart screenshot: {count}. \
Use integer bar indices 0 (leftmost visible bar) through {max_index} for start_time, end_time, fromTime, and toTime. \
The rightmost index {max_index} may be future whitespace beyond the last candle. \
Anchor pattern geometry on bars 0 through {last_candle} (last candle with price data). \
Place the actionable exit/breakout on bar {last_candle} unless price already broke earlier. \
Do not guess Unix timestamps.\n"
        );
        if offset > 0 {
            let _ = FmtWrite::write_fmt(
                &mut block,
                format_args!(
                    "Bar index 0 corresponds to candle offset {offset} in the loaded series.\n"
                ),
            );
        }
        if let (Some(low), Some(high)) = (viewport.price_low, viewport.price_high) {
            let _ = FmtWrite::write_fmt(
                &mut block,
                format_args!(
                    "Visible price range on the chart: approximately {low:.2} to {high:.2}. \
Express fromPrice and toPrice within this range.\n"
                ),
            );
        }
        Some(block)
    });
    let instruction = format!(
        "You are analyzing exactly {} price-chart image(s) for pattern recognition. \
Use the system instructions to identify classical chart patterns and return a single JSON object only. \
The images are {}. The labels below tell you which panel each image is (e.g. Price, timeframe, origin).\n\n\
Return EXACTLY ONE JSON object with the following shape (JSON only; markdown fences are acceptable):\n\
{{\"patterns\":[...]}}\n\n\
REQUIRED: `patterns` must contain at least one entry with full geometry \
(start_time, end_time, lines, levels, targets, invalidation). The canonical catalog defines allowed ids; \
commit to the best match you can — an empty array is not accepted. \
Trader use case: decision at the current moment; anchor the pattern on recent bars at the right edge of the screenshot.\n\n\
Do not include any explanation outside the JSON; put short reasoning per pattern in the `comment` field instead.",
        p.image_count, p.index_list
    );
    let finance_block = format_finance_candidates_for_pattern_vision(p.finance_candidates);
    let plan_block = p
        .finance_plan
        .map_or_default(format_finance_plan_for_pattern_vision);
    let bar_block = bar_index_block.unwrap_or_default();
    format!(
        "{context_block}{}{bar_block}{finance_block}{plan_block}{instruction}",
        p.labels_line
    )
}

struct PatternRecognitionStepParams<'a> {
    session: &'a mut actix_ws::Session,
    screenshot_images: &'a [String],
    screenshot_image_entries: Option<&'a [crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
    ctx: Option<&'a crate::routes::handlers::llm::LlmChatContext>,
    context_symbol: Option<&'a str>,
    context_timeframe: Option<&'a str>,
    context_exchange_id: Option<u64>,
    finance_candidates: &'a [PatternCandidate],
    finance_plan: Option<&'a PlanPayload>,
    router: &'a open_trading_llm::LlmRouter,
    provider: open_trading_llm::LlmProvider,
    vision_model: &'a str,
    chart_viewport: Option<&'a crate::routes::handlers::llm::ChartViewportDto>,
}

/// Runs pattern-recognition vision (when enabled) and streams structured pattern JSON to the frontend.
fn log_pattern_frame_stream(detection: &PatternDetectionResult, parse_ok: bool) {
    if let Some(first) = detection.patterns.first() {
        info!(
            step = "pattern_frame_stream",
            pattern_id = %first.id,
            pattern_name = %first.name,
            target_count = first.targets.len(),
            line_count = first.lines.len(),
            invalidation = first.invalidation,
            "llm_workflow streaming pattern frame to client"
        );
    } else {
        info!(
            step = "pattern_frame_stream",
            pattern_count = 0,
            parse_ok,
            "llm_workflow streaming empty pattern frame to client"
        );
    }
}

async fn call_pattern_vision_llm(
    router: &open_trading_llm::LlmRouter,
    provider: &str,
    vision_model: &str,
    user_content: &str,
    imgs: &[String],
) -> Result<(String, Option<u32>), open_trading_llm::LlmError> {
    let vision_system = open_trading_llm::LlmMessage::system(pattern_recognition_vision_prompt());
    let vision_user = open_trading_llm::LlmMessage::user_with_images(user_content, imgs.to_vec());
    let vision_messages = [vision_system, vision_user];
    let response = router
        .chat(provider, &vision_messages, None, vision_model)
        .await?;
    Ok((
        response.message.content.trim().to_string(),
        response.usage.map(|u| u.prompt_tokens),
    ))
}

struct PatternRecognitionCoreParams<'a> {
    screenshot_images: &'a [String],
    screenshot_image_entries: Option<&'a [crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
    context_symbol: Option<&'a str>,
    context_timeframe: Option<&'a str>,
    context_exchange_id: Option<u64>,
    finance_candidates: &'a [PatternCandidate],
    finance_plan: Option<&'a PlanPayload>,
    router: &'a open_trading_llm::LlmRouter,
    provider: &'a str,
    vision_model: &'a str,
    chart_viewport: Option<&'a crate::routes::handlers::llm::ChartViewportDto>,
    bar_count: Option<u32>,
}

fn pattern_vision_api_failure_outcome(
    p: &PatternRecognitionCoreParams<'_>,
    user_content: &str,
    err: &open_trading_llm::LlmError,
) -> PatternRecognitionOutcome {
    let err_msg = llm_error_display(err);
    warn!(
        error = %llm_error_log_display(err),
        step = "pattern_vision_api_failed",
        "Pattern recognition vision call failed"
    );
    write_pattern_vision_llm_logs(&PatternVisionLlmLogParams {
        provider: p.provider,
        vision_model: p.vision_model,
        system_content: pattern_recognition_vision_prompt(),
        user_content,
        raw_content: &format!("API error: {}\n", err.detail_message()),
        images: p.screenshot_images,
        parse_ok: false,
        pattern_count: 0,
        received_image_count: p.screenshot_images.len(),
        parse_error: None,
        extracted_json: None,
    });
    PatternRecognitionOutcome {
        detection: PatternDetectionResult::default(),
        parse_ok: false,
        vision_error: Some(err_msg),
        parse_error: None,
    }
}

/// Runs pattern vision + parse/clamp without WebSocket I/O (shared by chat WS and HTTP invoke).
async fn pattern_recognition_core(
    p: PatternRecognitionCoreParams<'_>,
) -> PatternRecognitionOutcome {
    let imgs = p.screenshot_images;
    let labels_owned = vision_labels_from_entries(imgs, p.screenshot_image_entries);
    let n = imgs.len();
    let index_list: String = (1..=n)
        .map(|k| format!("Image {k}"))
        .collect::<Vec<_>>()
        .join(", ");
    let labels_line = pattern_vision_labels_line(labels_owned.as_deref());
    let user_content = build_pattern_vision_user_content(&PatternVisionUserContentParams {
        image_count: n,
        index_list: &index_list,
        labels_line: &labels_line,
        finance_candidates: p.finance_candidates,
        finance_plan: p.finance_plan,
        context_symbol: p.context_symbol,
        context_timeframe: p.context_timeframe,
        context_exchange_id: p.context_exchange_id,
        chart_viewport: p.chart_viewport,
    });
    let raw =
        match call_pattern_vision_llm(p.router, p.provider, p.vision_model, &user_content, imgs)
            .await
        {
            Ok((content, _)) => content,
            Err(err) => return pattern_vision_api_failure_outcome(&p, &user_content, &err),
        };
    let mut parse = parse_pattern_detection_from_content(&raw);
    if let Some(ref mut detection) = parse.detection {
        let last_candle = p.chart_viewport.and_then(|v| v.last_candle_index);
        clamp_detection_bar_indices(detection, p.bar_count, last_candle);
        reconcile_detection_triangle_ids(detection);
    }
    let detection = parse.detection.clone().unwrap_or_default();
    let parse_ok = parse.detection.is_some();
    if parse_ok && detection.patterns.is_empty() {
        info!(
            step = "pattern_recognition_empty",
            "llm_workflow pattern recognition returned no patterns"
        );
    }
    if !parse_ok {
        let detail = parse
            .error
            .as_deref()
            .unwrap_or("vision output could not be parsed as pattern JSON");
        warn!(
            raw_len = raw.len(),
            parse_error = %detail,
            extracted_len = parse.extracted_json.as_ref().map_or(0, String::len),
            step = "pattern_vision_json_parse_failed",
            "Pattern recognition vision JSON parse failed"
        );
    }
    write_pattern_vision_llm_logs(&PatternVisionLlmLogParams {
        provider: p.provider,
        vision_model: p.vision_model,
        system_content: pattern_recognition_vision_prompt(),
        user_content: &user_content,
        raw_content: &raw,
        images: imgs,
        parse_ok,
        pattern_count: detection.patterns.len(),
        received_image_count: imgs.len(),
        parse_error: parse.error.as_deref(),
        extracted_json: parse.extracted_json.as_deref(),
    });
    PatternRecognitionOutcome {
        detection,
        parse_ok,
        vision_error: None,
        parse_error: parse.error,
    }
}

async fn run_pattern_recognition_step(
    p: PatternRecognitionStepParams<'_>,
) -> Option<PatternRecognitionOutcome> {
    if p.screenshot_images.is_empty() || p.vision_model.is_empty() {
        return None;
    }
    if p.chart_viewport.is_none() {
        warn!(
            step = "pattern_viewport_missing",
            "llm_workflow pattern recognition has no chart_viewport from client"
        );
    }
    let imgs = p.screenshot_images;
    let labels_owned = vision_labels_from_entries(imgs, p.screenshot_image_entries);
    let n = imgs.len();
    let index_list: String = (1..=n)
        .map(|k| format!("Image {k}"))
        .collect::<Vec<_>>()
        .join(", ");
    let labels_line = pattern_vision_labels_line(labels_owned.as_deref());
    let user_content_for_estimate =
        build_pattern_vision_user_content(&PatternVisionUserContentParams {
            image_count: n,
            index_list: &index_list,
            labels_line: &labels_line,
            finance_candidates: p.finance_candidates,
            finance_plan: p.finance_plan,
            context_symbol: p.context_symbol,
            context_timeframe: p.context_timeframe,
            context_exchange_id: p.context_exchange_id,
            chart_viewport: p.chart_viewport,
        });
    let pattern_messages = [
        open_trading_llm::LlmMessage::system(pattern_recognition_vision_prompt()),
        open_trading_llm::LlmMessage::user_with_images(&user_content_for_estimate, imgs.to_vec()),
    ];
    let pattern_estimate =
        open_trading_llm::estimate_messages_input_tokens(p.vision_model, &pattern_messages);
    emit_phase_status(
        p.session,
        "pattern_vision",
        p.vision_model,
        &p.provider,
        Some(pattern_estimate.total_tokens),
        None,
    )
    .await;
    let bar_count = pattern_vision_bar_count(p.ctx);
    let outcome = pattern_recognition_core(PatternRecognitionCoreParams {
        screenshot_images: imgs,
        screenshot_image_entries: p.screenshot_image_entries,
        context_symbol: p.context_symbol,
        context_timeframe: p.context_timeframe,
        context_exchange_id: p.context_exchange_id,
        finance_candidates: p.finance_candidates,
        finance_plan: p.finance_plan,
        router: p.router,
        provider: &p.provider,
        vision_model: p.vision_model,
        chart_viewport: p.chart_viewport,
        bar_count,
    })
    .await;
    if let Some(ref err_msg) = outcome.vision_error {
        let _ = p
            .session
            .text(send_chunk(&format!(
                "Pattern recognition failed: {err_msg}"
            )))
            .await;
        let _ = p.session.text(send_pattern(&outcome.detection, None)).await;
        return Some(outcome);
    }
    if !outcome.parse_ok {
        let detail = outcome
            .parse_error
            .as_deref()
            .unwrap_or("vision output could not be parsed as pattern JSON");
        let user_msg = format_pattern_vision_parse_user_message(detail);
        let _ = p.session.text(send_chunk(&user_msg)).await;
    }
    log_pattern_frame_stream(&outcome.detection, outcome.parse_ok);
    let _ = p
        .session
        .text(send_pattern(&outcome.detection, p.chart_viewport))
        .await;
    Some(outcome)
}

/// Result of HTTP/MCP pattern recognition invoke (same vision path as chat).
#[derive(Debug)]
pub struct PatternInvokeResult {
    pub patterns_json: serde_json::Value,
    pub parse_ok: bool,
    pub error: Option<String>,
    pub illustration_data_url: Option<String>,
}

/// Strips a `data:image/...;base64,` prefix when present (www usually sends raw base64).
fn strip_screenshot_data_url(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed.find("base64,").map_or_else(
        || trimmed.to_string(),
        |idx| trimmed[idx + "base64,".len()..].trim().to_string(),
    )
}

type PatternVisionImagePrep = (
    Vec<String>,
    Option<Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>>,
);

fn prepare_pattern_invoke_images(
    screenshot_images: Vec<String>,
    screenshot_image_entries: Option<Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>>,
) -> Result<PatternVisionImagePrep, crate::error::ApiError> {
    let all_images: Vec<String> = screenshot_images
        .into_iter()
        .map(|s| strip_screenshot_data_url(&s))
        .filter(|s| !s.is_empty())
        .collect();
    if all_images.is_empty() {
        return Err(crate::error::ApiError::BadRequest(
            "screenshot_images is required (at least one base64 chart image)".into(),
        ));
    }
    let entries = screenshot_image_entries.unwrap_or_default();
    let is_pattern_reco = |e: &crate::routes::handlers::llm::ScreenshotImageEntryDto| {
        e.chart_type
            .as_deref()
            .is_some_and(|t| matches!(t, "patternReco" | "pattern_reco"))
    };
    let tagged_pattern_images: Vec<String> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| is_pattern_reco(e))
        .filter_map(|(i, _)| all_images.get(i).cloned())
        .collect();
    let tagged_entries: Vec<_> = entries
        .iter()
        .filter(|e| is_pattern_reco(e))
        .cloned()
        .collect();
    let images = resolve_pattern_vision_images(true, &tagged_pattern_images, &all_images);
    if images.is_empty() {
        return Err(crate::error::ApiError::BadRequest(
            "no pattern chart image resolved from screenshot_images".into(),
        ));
    }
    let entries_owned =
        pattern_entries_for_vision_images(&images, &tagged_entries, Some(&entries), &all_images);
    Ok((images, entries_owned))
}

async fn maybe_pattern_illustration_data_url(
    request: bool,
    outcome: &PatternRecognitionOutcome,
    images: &[String],
    illustration_model: Option<&str>,
) -> Option<String> {
    use crate::routes::handlers::llm::{
        resolve_global_illustration_service, resolve_illustration_model_for_request,
    };

    if !(request
        && outcome.parse_ok
        && !outcome.detection.patterns.is_empty()
        && outcome.vision_error.is_none())
    {
        return None;
    }
    let global = resolve_global_illustration_service()?;
    let ill_model = resolve_illustration_model_for_request(illustration_model);
    if ill_model.trim().is_empty() {
        return None;
    }
    let image_b64 = images.first()?.trim();
    if image_b64.is_empty() {
        return None;
    }
    let image_png = match base64::engine::general_purpose::STANDARD.decode(image_b64) {
        Ok(png) if !png.is_empty() => png,
        _ => {
            warn!(
                step = "pattern_illustration_invoke_skipped",
                reason = "invalid_base64"
            );
            return None;
        }
    };
    let prompt = build_pattern_illustration_prompt(&outcome.detection);
    match open_trading_llm::edit_image(open_trading_llm::IllustrationEditParams {
        backend_id: &global.backend_id,
        api: global.api,
        model: &ill_model,
        image_png: &image_png,
        prompt: &prompt,
    })
    .await
    {
        Ok(png) => {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
            Some(format!("data:image/png;base64,{b64}"))
        }
        Err(e) => {
            warn!(
                step = "pattern_illustration_invoke_failed",
                error = %e.user_message()
            );
            None
        }
    }
}

/// Runs pattern recognition (and optional illustration) for MCP/HTTP clients.
///
/// # Errors
/// Returns `ApiError::BadRequest` when screenshots or vision model are missing.
pub async fn invoke_pattern_recognition(
    params: PatternInvokeParams<'_>,
) -> Result<PatternInvokeResult, crate::error::ApiError> {
    use crate::routes::handlers::llm::{
        build_llm_router, resolve_pattern_vision_model, resolve_vision_model,
    };

    let (images, entries_owned) =
        prepare_pattern_invoke_images(params.screenshot_images, params.screenshot_image_entries)?;

    let vision_provider_id = params
        .vision_provider
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("ollama")
        .to_string();
    let vision_model_resolved = resolve_vision_model(&vision_provider_id, params.vision_model);
    if vision_model_resolved.trim().is_empty() {
        return Err(crate::error::ApiError::BadRequest(
            "Select a vision model before sending screenshots (vision_model or VISION_*_MODEL env)."
                .into(),
        ));
    }
    let pattern_model = resolve_pattern_vision_model(&vision_provider_id, &vision_model_resolved);
    let router = build_llm_router(params.credentials);
    let bar_count = params.chart_viewport.and_then(|v| v.bar_count);
    let outcome = pattern_recognition_core(PatternRecognitionCoreParams {
        screenshot_images: &images,
        screenshot_image_entries: entries_owned.as_deref(),
        context_symbol: params.symbol,
        context_timeframe: params.timeframe,
        context_exchange_id: params.exchange_id,
        finance_candidates: params.finance_candidates,
        finance_plan: None,
        router: &router,
        provider: &vision_provider_id,
        vision_model: &pattern_model,
        chart_viewport: params.chart_viewport,
        bar_count,
    })
    .await;

    let patterns_json = serde_json::to_value(&outcome.detection)
        .unwrap_or_else(|_| serde_json::json!({ "patterns": [] }));
    let error = outcome
        .vision_error
        .clone()
        .or_else(|| outcome.parse_error.clone());
    let illustration_data_url = maybe_pattern_illustration_data_url(
        params.request_pattern_illustration,
        &outcome,
        &images,
        params.illustration_model,
    )
    .await;

    Ok(PatternInvokeResult {
        patterns_json,
        parse_ok: outcome.parse_ok,
        error,
        illustration_data_url,
    })
}

/// Inputs for [`invoke_pattern_recognition`].
pub struct PatternInvokeParams<'a> {
    pub screenshot_images: Vec<String>,
    pub screenshot_image_entries:
        Option<Vec<crate::routes::handlers::llm::ScreenshotImageEntryDto>>,
    pub symbol: Option<&'a str>,
    pub timeframe: Option<&'a str>,
    pub exchange_id: Option<u64>,
    pub chart_viewport: Option<&'a crate::routes::handlers::llm::ChartViewportDto>,
    pub vision_provider: Option<&'a str>,
    pub vision_model: Option<&'a str>,
    pub request_pattern_illustration: bool,
    pub illustration_model: Option<&'a str>,
    pub credentials: Option<&'a crate::routes::handlers::llm::LlmRequestCredentials>,
    pub finance_candidates: &'a [PatternCandidate],
}

/// Result of HTTP/MCP trading-plan invoke (`request_plan` path, no Nest persist).
#[derive(Debug, Serialize)]
pub struct TradingPlanInvokeResult {
    pub analysis: String,
    pub plan: Option<PlanPayload>,
    pub chat: String,
}

/// Inputs for [`invoke_trading_plan`].
pub struct TradingPlanInvokeParams<'a> {
    pub symbol: &'a str,
    pub timeframe: &'a str,
    pub exchange_id: u64,
    pub market_type: Option<&'a str>,
    pub message: Option<&'a str>,
    pub user_sentiment: Option<&'a str>,
    pub finance_provider: Option<&'a str>,
    pub finance_model: Option<&'a str>,
    pub chat_provider: Option<&'a str>,
    pub chat_model: Option<&'a str>,
    pub credentials: Option<&'a LlmRequestCredentials>,
    pub precompute_config: Option<&'a PrecomputeConfigDto>,
}

/// In-process tools for HTTP trading-plan chat (excludes `generate_trading_plan` to avoid recursion).
struct InvokePlanToolProvider {
    allow_compute_plan_levels: bool,
    sentiment_hint: Option<String>,
}

#[async_trait::async_trait]
impl open_trading_llm::ToolProvider for InvokePlanToolProvider {
    async fn list_tools(
        &self,
    ) -> Result<Vec<open_trading_llm::LlmToolDef>, open_trading_llm::LlmError> {
        let mut tools = open_trading_mcp::get_tool_definitions();
        tools.retain(|t| {
            t.name != "generate_trading_plan"
                && t.name != "list_llm_providers"
                && t.name != "list_llm_models"
                && t.name != "list_ollama_models"
                && (self.allow_compute_plan_levels || t.name != COMPUTE_PLAN_LEVELS_TOOL)
        });
        Ok(tools)
    }

    async fn call_tool(
        &self,
        name: &str,
        arguments: &str,
    ) -> Result<String, open_trading_llm::LlmError> {
        if name == "generate_trading_plan" {
            return Err(open_trading_llm::LlmError::ToolProvider(
                "generate_trading_plan is not available inside invoke_trading_plan".into(),
            ));
        }
        let args = if name == COMPUTE_PLAN_LEVELS_TOOL {
            if !self.allow_compute_plan_levels {
                return Err(open_trading_llm::LlmError::ToolProvider(
                    "compute_plan_levels is not allowed this turn".into(),
                ));
            }
            normalize_compute_plan_levels_args(arguments, self.sentiment_hint.as_deref())?
        } else {
            arguments.to_string()
        };
        open_trading_mcp::run_tool(name, &args)
            .await
            .map_err(|e| open_trading_llm::LlmError::ToolProvider(e.to_string()))
    }
}

fn resolve_chat_model_for_invoke(provider: &str, from_context: Option<&str>) -> String {
    if let Some(s) = from_context.map(str::trim).filter(|s| !s.is_empty()) {
        return s.to_string();
    }
    let env_key = format!("CHAT_{}_MODEL", provider.to_uppercase().replace('-', "_"));
    if let Ok(model) = std::env::var(&env_key) {
        let trimmed = model.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    resolve_finance_model(provider, None)
}

struct InvokePlanModels {
    chat_provider_id: String,
    finance_provider_id: String,
    finance_model: String,
    chat_model: String,
}

fn resolve_invoke_plan_models(
    params: &TradingPlanInvokeParams<'_>,
) -> Result<InvokePlanModels, crate::error::ApiError> {
    let chat_provider_id = params
        .chat_provider
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("ollama")
        .to_string();
    if !open_trading_llm::is_known_provider_id(&chat_provider_id) {
        return Err(crate::error::ApiError::BadRequest(format!(
            "unknown chat provider: {chat_provider_id}"
        )));
    }
    let finance_provider_id = params
        .finance_provider
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(chat_provider_id.as_str())
        .to_string();
    if !open_trading_llm::is_known_provider_id(&finance_provider_id) {
        return Err(crate::error::ApiError::BadRequest(format!(
            "unknown finance provider: {finance_provider_id}"
        )));
    }
    let finance_model = resolve_finance_model(&finance_provider_id, params.finance_model);
    let chat_model = resolve_chat_model_for_invoke(&chat_provider_id, params.chat_model);
    if finance_model.trim().is_empty() {
        return Err(crate::error::ApiError::BadRequest(
            "Select a finance model (finance_model or FINANCE_*_MODEL env).".into(),
        ));
    }
    if chat_model.trim().is_empty() {
        return Err(crate::error::ApiError::BadRequest(
            "Select a chat model (chat_model or CHAT_*_MODEL / FINANCE_*_MODEL env).".into(),
        ));
    }
    Ok(InvokePlanModels {
        chat_provider_id,
        finance_provider_id,
        finance_model,
        chat_model,
    })
}

async fn invoke_plan_finance_analysis(
    router: &open_trading_llm::LlmRouter,
    models: &InvokePlanModels,
    user_message: &str,
    symbol: &str,
    timeframe: &str,
    exchange_id: u64,
    precomputed_market: &serde_json::Value,
) -> Result<String, crate::error::ApiError> {
    let finance_provider = parse_provider(&models.finance_provider_id);
    let finance_user_content = build_finance_user_content(
        user_message,
        Some(symbol),
        Some(timeframe),
        Some(exchange_id),
        Some(precomputed_market),
        true,
        false,
    );
    let finance_messages = [
        open_trading_llm::LlmMessage::system(finance_engine_system_prompt()),
        open_trading_llm::LlmMessage::user(finance_user_content),
    ];
    match router
        .chat(
            &finance_provider,
            &finance_messages,
            None,
            &models.finance_model,
        )
        .await
    {
        Ok(resp) => Ok(resp.message.content.trim().to_string()),
        Err(e) => Err(crate::error::ApiError::BadRequest(format!(
            "Finance analysis failed: {e}"
        ))),
    }
}

async fn invoke_plan_chat_phase(
    router: &open_trading_llm::LlmRouter,
    models: &InvokePlanModels,
    user_message: &str,
    analysis: &str,
    user_sentiment: Option<&str>,
) -> (String, Option<PlanPayload>) {
    let mut chat_messages = vec![
        open_trading_llm::LlmMessage::system(chat_system_prompt()),
        open_trading_llm::LlmMessage::user(format!(
            "{user_message}\n\nThis turn: request_plan = true.\nThis turn: request_pattern_reco = false."
        )),
    ];
    append_finance_summary_to_last_user_message(&mut chat_messages, analysis);
    append_compute_plan_levels_allowed_flag(&mut chat_messages, true);

    let allow_compute_plan_levels = !finance_plan_ready(&chat_messages);
    let tools = InvokePlanToolProvider {
        allow_compute_plan_levels,
        sentiment_hint: user_sentiment.map(str::to_string),
    };
    let chat_provider = parse_provider(&models.chat_provider_id);

    match open_trading_llm::chat_with_tools(
        router,
        chat_provider,
        &chat_messages,
        &models.chat_model,
        Some(&tools),
        MAX_TOOL_ROUNDS,
    )
    .await
    {
        Ok((response, final_messages)) => {
            let chat_content = response.message.content.trim().to_string();
            let plan = resolve_plan_from_messages(&final_messages, &chat_content);
            (chat_content, plan)
        }
        Err(e) => {
            let plan = parse_plan_from_content(analysis);
            (format!("Chat phase failed: {e}"), plan)
        }
    }
}

/// Runs finance + chat with `request_plan` (same service as www AI chat plan toggle). No Nest persist.
///
/// # Errors
/// Returns `ApiError::BadRequest` when symbol/timeframe missing or models empty; other LLM failures surface as empty analysis/chat with optional plan.
#[allow(clippy::future_not_send)]
pub async fn invoke_trading_plan(
    params: TradingPlanInvokeParams<'_>,
) -> Result<TradingPlanInvokeResult, crate::error::ApiError> {
    let symbol = params.symbol.trim();
    let timeframe = params.timeframe.trim();
    if symbol.is_empty() || timeframe.is_empty() {
        return Err(crate::error::ApiError::BadRequest(
            "symbol and timeframe are required".into(),
        ));
    }

    let models = resolve_invoke_plan_models(&params)?;
    let precomputed = build_precomputed_market_json(
        Some(symbol),
        Some(timeframe),
        Some(params.exchange_id),
        params.market_type,
        params.precompute_config,
        PrecomputeLiveFeeds {
            ticker_state: None,
            order_book_state: None,
            order_book_registry: None,
        },
    )
    .await;
    let Some(precomputed_market) = precomputed else {
        return Err(crate::error::ApiError::BadRequest(
            "could not build precomputed market data (check symbol, timeframe, exchange_id)".into(),
        ));
    };

    let user_message = params
        .message
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Generate a structured trading plan for this market.");
    let router = build_llm_router(params.credentials);
    let analysis = invoke_plan_finance_analysis(
        &router,
        &models,
        user_message,
        symbol,
        timeframe,
        params.exchange_id,
        &precomputed_market,
    )
    .await?;
    let (chat, plan) = invoke_plan_chat_phase(
        &router,
        &models,
        user_message,
        &analysis,
        params.user_sentiment,
    )
    .await;
    let plan = plan.or_else(|| parse_plan_from_content(&analysis));

    Ok(TradingPlanInvokeResult {
        analysis,
        plan,
        chat,
    })
}

/// Labels for vision from `screenshot_image_entries` when length matches image count; otherwise None.
fn vision_labels_from_entries(
    imgs: &[String],
    entries: Option<&[crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
) -> Option<Vec<String>> {
    entries
        .filter(|e| e.len() == imgs.len())
        .map(|e| e.iter().map(|x| x.label.clone()).collect())
}

fn log_vision_step_skipped(image_count: usize, vision_model_empty: bool, has_pattern_reco: bool) {
    info!(
        step = "vision_llm_skipped",
        reason = "no_images_or_empty_model",
        image_count,
        vision_model_empty,
        has_pattern_reco,
        "llm_workflow"
    );
}

/// Returns owned images to process, or the value to return early when vision is skipped.
fn resolve_vision_step_images(
    screenshot_images: Option<Vec<String>>,
    vision_model: &str,
    has_pattern_reco: bool,
) -> Result<Vec<String>, Option<Vec<String>>> {
    let images = match screenshot_images {
        Some(v) if !v.is_empty() => v,
        other => {
            log_vision_step_skipped(
                other.as_ref().map_or(0, Vec::len),
                vision_model.is_empty(),
                has_pattern_reco,
            );
            return Err(other);
        }
    };
    if vision_model.is_empty() {
        log_vision_step_skipped(images.len(), true, has_pattern_reco);
        return Err(Some(images));
    }
    Ok(images)
}

async fn run_vision_step(
    session: &mut actix_ws::Session,
    messages: &mut [open_trading_llm::LlmMessage],
    params: VisionStepParams<'_>,
) -> VisionStepOutcome {
    let VisionStepParams {
        screenshot_images,
        screenshot_image_entries,
        context_symbol,
        context_timeframe,
        context_exchange_id,
        router,
        provider,
        vision_model,
    } = params;
    let has_pattern_reco = screenshot_image_entries.as_deref().is_some_and(|entries| {
        entries.iter().any(|e| {
            e.chart_type
                .as_deref()
                .is_some_and(|t| matches!(t, "patternReco" | "pattern_reco"))
        })
    });
    let images = match resolve_vision_step_images(screenshot_images, vision_model, has_pattern_reco)
    {
        Ok(v) => v,
        Err(early) => {
            return VisionStepOutcome {
                screenshot_images: early,
                llm_failed: false,
            };
        }
    };
    let imgs = &images;
    let labels_owned = vision_labels_from_entries(imgs, screenshot_image_entries.as_deref());
    if let Some(ref entries) = screenshot_image_entries {
        info!(
            step = "vision_image_label_mapping",
            image_count = imgs.len(),
            entries_count = entries.len(),
            labels_match = entries.len() == imgs.len(),
            has_pattern_reco,
            "llm_workflow"
        );
    }
    let labels_slice = labels_owned.as_deref();
    let context_block = vision_context_line(context_symbol, context_timeframe, context_exchange_id);

    match run_vision_batches(
        imgs,
        labels_slice,
        &context_block,
        vision_model,
        router,
        &provider,
    )
    .await
    {
        Ok((combined_prompt, combined_summary, peak_token_messages, usage_total)) => {
            if let Some(usage) = usage_total {
                emit_phase_status(
                    session,
                    "vision",
                    vision_model,
                    &provider,
                    None,
                    Some(usage),
                )
                .await;
            }
            finish_vision_step_success(
                messages,
                &VisionStepSuccessParams {
                    provider: &provider,
                    vision_model,
                    imgs,
                    combined_prompt: &combined_prompt,
                    combined_summary: &combined_summary,
                    peak_token_messages: &peak_token_messages,
                    context_symbol,
                    context_timeframe,
                    context_exchange_id,
                    screenshot_image_entries: screenshot_image_entries.as_deref(),
                },
            )
        }
        Err(err_msg) => {
            finish_vision_step_error(
                session,
                &VisionStepErrorParams {
                    provider: &provider,
                    vision_model,
                    imgs: images,
                    err_msg: &err_msg,
                    context_symbol,
                    context_timeframe,
                    context_exchange_id,
                    screenshot_image_entries: screenshot_image_entries.as_deref(),
                },
            )
            .await
        }
    }
}

struct VisionStepSuccessParams<'a> {
    provider: &'a str,
    vision_model: &'a str,
    imgs: &'a [String],
    combined_prompt: &'a str,
    combined_summary: &'a str,
    peak_token_messages: &'a [open_trading_llm::LlmMessage],
    context_symbol: Option<&'a str>,
    context_timeframe: Option<&'a str>,
    context_exchange_id: Option<u64>,
    screenshot_image_entries: Option<&'a [crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
}

fn finish_vision_step_success(
    messages: &mut [open_trading_llm::LlmMessage],
    p: &VisionStepSuccessParams<'_>,
) -> VisionStepOutcome {
    write_vision_llm_logs(VisionLlmLogParams {
        provider: p.provider,
        vision_model: p.vision_model,
        prompt_content: p.combined_prompt,
        summary_file_content: p.combined_summary,
        token_messages: p.peak_token_messages,
        received_image_count: p.imgs.len(),
        received_context: Some((p.context_symbol, p.context_timeframe, p.context_exchange_id)),
        received_entries: p.screenshot_image_entries,
    });
    append_vision_summary_to_last_user_message(
        messages,
        p.combined_summary,
        p.screenshot_image_entries,
        p.context_symbol,
        p.context_timeframe,
        p.context_exchange_id,
    );
    VisionStepOutcome {
        screenshot_images: None,
        llm_failed: false,
    }
}

struct VisionStepErrorParams<'a> {
    provider: &'a str,
    vision_model: &'a str,
    imgs: Vec<String>,
    err_msg: &'a str,
    context_symbol: Option<&'a str>,
    context_timeframe: Option<&'a str>,
    context_exchange_id: Option<u64>,
    screenshot_image_entries: Option<&'a [crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
}

async fn finish_vision_step_error(
    session: &mut actix_ws::Session,
    p: &VisionStepErrorParams<'_>,
) -> VisionStepOutcome {
    let fail_messages = [
        open_trading_llm::LlmMessage::system(vision_summary_system_prompt()),
        open_trading_llm::LlmMessage::user_with_images("", p.imgs.clone()),
    ];
    write_vision_llm_logs(VisionLlmLogParams {
        provider: p.provider,
        vision_model: p.vision_model,
        prompt_content: "(vision failed)",
        summary_file_content: &format!("Vision model call failed: {}", p.err_msg),
        token_messages: &fail_messages,
        received_image_count: p.imgs.len(),
        received_context: Some((p.context_symbol, p.context_timeframe, p.context_exchange_id)),
        received_entries: p.screenshot_image_entries,
    });
    warn!(
        error = %p.err_msg,
        "Vision model call failed; aborting downstream pipeline"
    );
    let _ = session
        .text(send_chunk(&format!("Vision failed: {}", p.err_msg)))
        .await;
    VisionStepOutcome {
        screenshot_images: Some(p.imgs.clone()),
        llm_failed: true,
    }
}

/// Appends the combined vision summary to the last user message, with optional index→label mapping and symbol/exchange/timeframe header, and clears images.
fn append_vision_summary_to_last_user_message(
    messages: &mut [open_trading_llm::LlmMessage],
    combined_summary: &str,
    received_entries: Option<&[crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
    context_symbol: Option<&str>,
    context_timeframe: Option<&str>,
    context_exchange_id: Option<u64>,
) {
    if let Some(user_msg) = messages
        .iter_mut()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
    {
        if !combined_summary.is_empty() {
            let mut header = String::new();
            if let Some(s) = context_symbol {
                let s = s.trim();
                if !s.is_empty() {
                    let _ = FmtWrite::write_fmt(
                        &mut header,
                        std::format_args!("Context: Symbol {s}. "),
                    );
                }
            }
            if let Some(eid) = context_exchange_id {
                let label = Exchange::from_id(eid)
                    .map_or_else(|| eid.to_string(), |ex| ex.label().to_string());
                let _ = FmtWrite::write_fmt(&mut header, std::format_args!("Exchange: {label}. "));
            }
            if let Some(tf_str) = context_timeframe {
                let tf = format_timeframe_for_vision(tf_str.trim());
                if !tf.is_empty() {
                    let _ = FmtWrite::write_fmt(&mut header, std::format_args!("Timeframe: {tf}."));
                }
            }
            if !header.is_empty() {
                header.push_str("\n\n");
            }
            let entries_block = received_entries.map_or_default(|entries| {
                let lines: Vec<String> = entries
                    .iter()
                    .map(|e| format!("  {}: {} (origin: {})", e.index, e.label, e.origin))
                    .collect();
                format!("Image index → label (origin):\n{}\n\n", lines.join("\n"))
            });
            let _ = FmtWrite::write_fmt(
                &mut user_msg.content,
                std::format_args!(
                    "\n\n---\nVision analysis of the user's chart screenshots (full output from the vision model; use this as the authoritative description of each chart/indicator when answering):\n{header}{entries_block}{combined_summary}"
                ),
            );
        }
        user_msg.images = None;
    }
}

/// Appends the finance summary block to the last user message (for chat to fuse with vision and precomputed).
fn append_finance_summary_to_last_user_message(
    messages: &mut [open_trading_llm::LlmMessage],
    finance_block: &str,
) {
    if finance_block.trim().is_empty() {
        return;
    }
    if let Some(user_msg) = messages
        .iter_mut()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
    {
        let _ = FmtWrite::write_fmt(
            &mut user_msg.content,
            std::format_args!("\n\n---\n{FINANCE_BLOCK_HEADER}\n{finance_block}"),
        );
    }
}

const PRECOMPUTED_DAYS_PER_YEAR: usize = 366;
const PRECOMPUTED_LAST_24D_1D_BARS: usize = 24;
const PRECOMPUTED_LAST_WEEK_4H_BARS: usize = 42;
const PRECOMPUTED_LAST_DAY_1H_BARS: usize = 24;
const PRECOMPUTED_LAST_6H_15M_BARS: usize = 24;

struct PrecomputedPerfWindows {
    last_24d_1d: Option<serde_json::Value>,
    last_week_4h: Option<serde_json::Value>,
    last_day_1h: Option<serde_json::Value>,
    last_6h_15m: Option<serde_json::Value>,
    yearly: Option<serde_json::Value>,
    panel_1d: Option<serde_json::Value>,
}

impl PrecomputedPerfWindows {
    const fn new() -> Self {
        Self {
            last_24d_1d: None,
            last_week_4h: None,
            last_day_1h: None,
            last_6h_15m: None,
            yearly: None,
            panel_1d: None,
        }
    }
}

struct PrecomputedOhlcSections {
    ohlc: serde_json::Map<String, serde_json::Value>,
    ranges: serde_json::Map<String, serde_json::Value>,
    indicators: serde_json::Map<String, serde_json::Value>,
}

impl PrecomputedOhlcSections {
    fn new() -> Self {
        Self {
            ohlc: serde_json::Map::new(),
            ranges: serde_json::Map::new(),
            indicators: serde_json::Map::new(),
        }
    }

    fn insert_into_root(&self, root: &mut serde_json::Map<String, serde_json::Value>) {
        if !self.ohlc.is_empty() {
            root.insert(
                "ohlc".to_string(),
                serde_json::Value::Object(self.ohlc.clone()),
            );
        }
        if !self.ranges.is_empty() {
            root.insert(
                "ranges".to_string(),
                serde_json::Value::Object(self.ranges.clone()),
            );
        }
        if !self.indicators.is_empty() {
            root.insert(
                "indicators".to_string(),
                serde_json::Value::Object(self.indicators.clone()),
            );
        }
    }
}

fn precomputed_ohlc_range_object(
    start: i64,
    end: i64,
) -> serde_json::Map<String, serde_json::Value> {
    let mut range = serde_json::Map::new();
    range.insert(
        "open_time_start".to_string(),
        serde_json::Value::Number(start.into()),
    );
    range.insert(
        "open_time_end".to_string(),
        serde_json::Value::Number(end.into()),
    );
    if let (Some(start_dt), Some(end_dt)) = (
        Utc.timestamp_millis_opt(start).single(),
        Utc.timestamp_millis_opt(end).single(),
    ) {
        range.insert(
            "open_time_start_human".to_string(),
            serde_json::Value::String(start_dt.to_rfc3339()),
        );
        range.insert(
            "open_time_end_human".to_string(),
            serde_json::Value::String(end_dt.to_rfc3339()),
        );
    }
    range
}

fn precomputed_insert_ohlc_range(
    ranges: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    values: &[serde_json::Value],
) {
    if let Some((start, end)) = ohlc_open_time_range(values) {
        ranges.insert(
            key.to_string(),
            serde_json::Value::Object(precomputed_ohlc_range_object(start, end)),
        );
    }
}

fn precomputed_meta_object(
    sym: &str,
    tf: &str,
    eid: u64,
    market_type: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let mut meta = serde_json::Map::new();
    meta.insert(
        "symbol".to_string(),
        serde_json::Value::String(sym.to_string()),
    );
    meta.insert(
        "timeframe".to_string(),
        serde_json::Value::String(tf.to_string()),
    );
    meta.insert(
        "exchange_id".to_string(),
        serde_json::Value::Number(eid.into()),
    );
    meta.insert(
        "market_type".to_string(),
        serde_json::Value::String(market_type.to_string()),
    );
    let exchange_label =
        Exchange::from_id(eid).map_or_else(|| eid.to_string(), |ex| ex.label().to_string());
    meta.insert(
        "exchange".to_string(),
        serde_json::Value::String(exchange_label),
    );
    meta
}

async fn precomputed_market_by_symbol_json(
    sym: &str,
    eid: u64,
    market_type: &str,
) -> serde_json::Value {
    match shared::markets::market_by_symbol_response(eid, sym, Some(market_type)).await {
        Ok(value) => serde_json::to_value(value).unwrap_or(serde_json::Value::Null),
        Err(e) => serde_json::json!({ "error": e.to_string() }),
    }
}

async fn precomputed_live_ticker_json(
    sym: &str,
    eid: u64,
    market_type: open_trading_exchange::MarketType,
    precompute_config: Option<&PrecomputeConfigDto>,
    ticker_state: Option<&std::sync::Arc<open_trading_exchange::TickerState>>,
) -> serde_json::Value {
    if precompute_config.is_some_and(|c| !c.blocks.feed.include_feed_snapshot) {
        return serde_json::Value::Null;
    }
    let Some(ts) = ticker_state else {
        return serde_json::Value::Null;
    };
    match shared::markets::feed_snapshot_json(ts, sym, eid, Some(market_type.as_str())).await {
        Ok(mut value) => {
            if let Some(obj) = value.as_object_mut() {
                obj.insert(
                    "symbol".to_string(),
                    serde_json::Value::String(sym.to_string()),
                );
            }
            value
        }
        Err(e) => serde_json::json!({ "error": e.to_string() }),
    }
}

fn precomputed_indicator_for_values(
    values: &[serde_json::Value],
    interval: &str,
    precompute_config: Option<&PrecomputeConfigDto>,
) -> Option<serde_json::Value> {
    let ind = indicator_block_for_values(values)?;
    match precompute_config {
        Some(cfg) => filter_indicator_block_by_config(&ind, interval, cfg),
        None => {
            if should_compute_indicators_for_interval(interval) {
                Some(ind)
            } else {
                None
            }
        }
    }
}

fn precomputed_update_perf_from_interval(
    interval: &str,
    values: &[serde_json::Value],
    perf: &mut PrecomputedPerfWindows,
) {
    match interval {
        "1d" => {
            let len = values.len();
            if len >= PRECOMPUTED_LAST_24D_1D_BARS {
                let start = len - PRECOMPUTED_LAST_24D_1D_BARS;
                let ohlcv = parse_ohlcv(&values[start..]);
                if let Some(json) = performance_summary_json(&ohlcv) {
                    perf.last_24d_1d = Some(json);
                }
            }
            if len >= PRECOMPUTED_DAYS_PER_YEAR {
                let start = len - PRECOMPUTED_DAYS_PER_YEAR;
                let ohlcv = parse_ohlcv(&values[start..]);
                if let Some(json) = performance_summary_json(&ohlcv) {
                    perf.yearly = Some(json);
                }
            }
            let closes: Vec<f64> = values
                .iter()
                .filter_map(|v| v.get("close").and_then(serde_json::Value::as_f64))
                .collect();
            perf.panel_1d = performance_block_from_closes(&closes);
        }
        "4h" => {
            let len = values.len();
            if len >= PRECOMPUTED_LAST_WEEK_4H_BARS {
                let start = len - PRECOMPUTED_LAST_WEEK_4H_BARS;
                let ohlcv = parse_ohlcv(&values[start..]);
                if let Some(json) = performance_summary_json(&ohlcv) {
                    perf.last_week_4h = Some(json);
                }
            }
        }
        "1h" => {
            let len = values.len();
            if len >= PRECOMPUTED_LAST_DAY_1H_BARS {
                let start = len - PRECOMPUTED_LAST_DAY_1H_BARS;
                let ohlcv = parse_ohlcv(&values[start..]);
                if let Some(json) = performance_summary_json(&ohlcv) {
                    perf.last_day_1h = Some(json);
                }
            }
        }
        "15m" => {
            let len = values.len();
            if len >= PRECOMPUTED_LAST_6H_15M_BARS {
                let start = len - PRECOMPUTED_LAST_6H_15M_BARS;
                let ohlcv = parse_ohlcv(&values[start..]);
                if let Some(json) = performance_summary_json(&ohlcv) {
                    perf.last_6h_15m = Some(json);
                }
            }
        }
        _ => {}
    }
}

fn precomputed_append_exchange_catalog(root: &mut serde_json::Map<String, serde_json::Value>) {
    match serde_json::to_value(shared::markets::list_exchanges()) {
        Ok(json) => {
            root.insert("exchanges".to_string(), json);
        }
        Err(e) => {
            root.insert(
                "exchanges".to_string(),
                serde_json::json!({ "error": e.to_string() }),
            );
        }
    }
    let intervals_json: Vec<serde_json::Value> = shared::markets::ALL_OHLC_INTERVALS
        .iter()
        .map(|s| serde_json::Value::String((*s).to_string()))
        .collect();
    root.insert(
        "intervals".to_string(),
        serde_json::Value::Array(intervals_json),
    );
}

async fn precomputed_fetch_interval(
    sym: &str,
    eid: u64,
    interval: &str,
    market_type: &str,
    precompute_config: Option<&PrecomputeConfigDto>,
    sections: &mut PrecomputedOhlcSections,
    perf: &mut PrecomputedPerfWindows,
) {
    let limit = precomputed_ohlc_fetch_limit(interval, precompute_config);
    match shared::markets::market_ohlc_response(eid, sym, Some(interval), limit, Some(market_type))
        .await
    {
        Ok(values) => {
            precomputed_insert_ohlc_range(&mut sections.ranges, interval, &values);
            match precompute_config {
                Some(cfg) => {
                    if interval_in_precompute_list(&cfg.intervals.candles, interval) {
                        sections.ohlc.insert(
                            interval.to_string(),
                            serde_json::Value::Array(values.clone()),
                        );
                    }
                }
                None => {
                    sections.ohlc.insert(
                        interval.to_string(),
                        serde_json::Value::Array(values.clone()),
                    );
                }
            }
            if let Some(insert) =
                precomputed_indicator_for_values(&values, interval, precompute_config)
            {
                sections.indicators.insert(interval.to_string(), insert);
            }
            precomputed_update_perf_from_interval(interval, &values, perf);
        }
        Err(e) => {
            sections.ranges.insert(
                interval.to_string(),
                serde_json::json!({ "error": e.to_string() }),
            );
            sections.ohlc.insert(
                interval.to_string(),
                serde_json::json!({ "error": e.to_string() }),
            );
        }
    }
}

const CURRENT_VALUE_KEY: &str = "current_value";

async fn precomputed_append_current_value(
    sym: &str,
    eid: u64,
    chart_timeframe: &str,
    market_type: &str,
    precompute_config: Option<&PrecomputeConfigDto>,
    sections: &mut PrecomputedOhlcSections,
) {
    let Some(cfg) = precompute_config else {
        return;
    };
    if !precompute_any_current_value(cfg) {
        return;
    }
    let Some(interval) = map_timeframe_to_interval(chart_timeframe) else {
        return;
    };
    match shared::markets::market_ohlc_response(eid, sym, Some(interval), None, Some(market_type))
        .await
    {
        Ok(values) => {
            if cfg.intervals.candles_current_value()
                && let Some(bar) = latest_ohlc_bar(&values)
            {
                if let Some(open_time) = bar.get("open_time").and_then(serde_json::Value::as_i64) {
                    sections.ranges.insert(
                        CURRENT_VALUE_KEY.to_string(),
                        serde_json::Value::Object(precomputed_ohlc_range_object(
                            open_time, open_time,
                        )),
                    );
                }
                sections.ohlc.insert(CURRENT_VALUE_KEY.to_string(), bar);
            }
            if let Some(ind) = indicator_block_for_values(&values)
                && let Some(current) = format_current_value_indicator_block(&ind, cfg)
            {
                sections
                    .indicators
                    .insert(CURRENT_VALUE_KEY.to_string(), current);
            }
        }
        Err(e) => {
            let err = serde_json::json!({ "error": e.to_string() });
            if cfg.intervals.candles_current_value() {
                sections
                    .ranges
                    .insert(CURRENT_VALUE_KEY.to_string(), err.clone());
                sections
                    .ohlc
                    .insert(CURRENT_VALUE_KEY.to_string(), err.clone());
            }
            if cfg.intervals.macd_current_value()
                || cfg.intervals.rsi_current_value()
                || cfg.intervals.mfi_current_value()
                || cfg.intervals.volume_current_value()
            {
                sections
                    .indicators
                    .insert(CURRENT_VALUE_KEY.to_string(), err);
            }
        }
    }
}

async fn precomputed_fill_missing_trend_windows(
    sym: &str,
    eid: u64,
    market_type: &str,
    perf: &mut PrecomputedPerfWindows,
) {
    if (perf.last_24d_1d.is_none() || perf.yearly.is_none())
        && let Ok(values) = shared::markets::market_ohlc_response(
            eid,
            sym,
            Some("1d"),
            Some(shared::markets::OHLC_1D_LIMIT_FOR_PERFORMANCE),
            Some(market_type),
        )
        .await
    {
        let len = values.len();
        if perf.last_24d_1d.is_none() && len >= PRECOMPUTED_LAST_24D_1D_BARS {
            let start = len - PRECOMPUTED_LAST_24D_1D_BARS;
            let ohlcv = parse_ohlcv(&values[start..]);
            if let Some(json) = performance_summary_json(&ohlcv) {
                perf.last_24d_1d = Some(json);
            }
        }
        if perf.yearly.is_none() && len >= PRECOMPUTED_DAYS_PER_YEAR {
            let start = len - PRECOMPUTED_DAYS_PER_YEAR;
            let ohlcv = parse_ohlcv(&values[start..]);
            if let Some(json) = performance_summary_json(&ohlcv) {
                perf.yearly = Some(json);
            }
        }
    }
    if perf.last_week_4h.is_none() {
        let limit = u16::try_from(PRECOMPUTED_LAST_WEEK_4H_BARS).unwrap_or(42);
        if let Ok(values) = shared::markets::market_ohlc_response(
            eid,
            sym,
            Some("4h"),
            Some(limit),
            Some(market_type),
        )
        .await
            && values.len() >= PRECOMPUTED_LAST_WEEK_4H_BARS
        {
            let ohlcv = parse_ohlcv(&values);
            if let Some(json) = performance_summary_json(&ohlcv) {
                perf.last_week_4h = Some(json);
            }
        }
    }
    if perf.last_day_1h.is_none() {
        let limit = u16::try_from(PRECOMPUTED_LAST_DAY_1H_BARS).unwrap_or(24);
        if let Ok(values) = shared::markets::market_ohlc_response(
            eid,
            sym,
            Some("1h"),
            Some(limit),
            Some(market_type),
        )
        .await
            && values.len() >= PRECOMPUTED_LAST_DAY_1H_BARS
        {
            let ohlcv = parse_ohlcv(&values);
            if let Some(json) = performance_summary_json(&ohlcv) {
                perf.last_day_1h = Some(json);
            }
        }
    }
    if perf.last_6h_15m.is_none() {
        let limit = u16::try_from(PRECOMPUTED_LAST_6H_15M_BARS).unwrap_or(24);
        if let Ok(values) = shared::markets::market_ohlc_response(
            eid,
            sym,
            Some("15m"),
            Some(limit),
            Some(market_type),
        )
        .await
            && values.len() >= PRECOMPUTED_LAST_6H_15M_BARS
        {
            let ohlcv = parse_ohlcv(&values);
            if let Some(json) = performance_summary_json(&ohlcv) {
                perf.last_6h_15m = Some(json);
            }
        }
    }
}

fn precomputed_append_trends(
    root: &mut serde_json::Map<String, serde_json::Value>,
    perf: &PrecomputedPerfWindows,
) {
    let mut trends = serde_json::Map::new();
    if let Some(json) = &perf.last_24d_1d {
        trends.insert("trend_last_24d_1d".to_string(), json.clone());
    }
    if let Some(json) = &perf.last_week_4h {
        trends.insert("trend_last_week_4h".to_string(), json.clone());
    }
    if let Some(json) = &perf.last_day_1h {
        trends.insert("trend_last_day_1h".to_string(), json.clone());
    }
    if let Some(json) = &perf.last_6h_15m {
        trends.insert("trend_last_6h_15m".to_string(), json.clone());
    }
    if let Some(json) = &perf.yearly {
        trends.insert("trend_yearly".to_string(), json.clone());
    }
    if !trends.is_empty() {
        root.insert("trends".to_string(), serde_json::Value::Object(trends));
    }
}

async fn precomputed_append_performance_panel(
    sym: &str,
    eid: u64,
    market_type: &str,
    perf: &mut PrecomputedPerfWindows,
) {
    if perf.panel_1d.is_none()
        && let Ok(values) = shared::markets::market_ohlc_response(
            eid,
            sym,
            Some("1d"),
            Some(shared::markets::OHLC_1D_LIMIT_FOR_PERFORMANCE),
            Some(market_type),
        )
        .await
    {
        let closes: Vec<f64> = values
            .iter()
            .filter_map(|v| v.get("close").and_then(serde_json::Value::as_f64))
            .collect();
        perf.panel_1d = performance_block_from_closes(&closes);
    }
}

async fn precomputed_order_book_json(
    sym: &str,
    eid: u64,
    market_type: open_trading_exchange::MarketType,
    order_book_state: Option<&std::sync::Arc<open_trading_exchange::OrderBookState>>,
    order_book_registry: Option<
        &std::sync::Arc<open_trading_exchange::OrderBookSubscriptionRegistry>,
    >,
) -> serde_json::Value {
    let live_state = order_book_state.map(std::sync::Arc::as_ref);
    let registry = order_book_registry.map(std::sync::Arc::as_ref);
    match shared::markets::precompute_orderbook_json(sym, eid, market_type, live_state, registry)
        .await
    {
        Ok(value) => value,
        Err(error) => serde_json::json!({ "error": error.to_string() }),
    }
}

/// Live feed state refs passed into market precompute.
struct PrecomputeLiveFeeds<'a> {
    ticker_state: Option<&'a std::sync::Arc<open_trading_exchange::TickerState>>,
    order_book_state: Option<&'a std::sync::Arc<open_trading_exchange::OrderBookState>>,
    order_book_registry:
        Option<&'a std::sync::Arc<open_trading_exchange::OrderBookSubscriptionRegistry>>,
}

async fn build_precomputed_market_json(
    context_symbol: Option<&str>,
    context_timeframe: Option<&str>,
    context_exchange_id: Option<u64>,
    context_market_type: Option<&str>,
    precompute_config: Option<&PrecomputeConfigDto>,
    live_feeds: PrecomputeLiveFeeds<'_>,
) -> Option<serde_json::Value> {
    let (sym, tf, eid) = match (context_symbol, context_timeframe, context_exchange_id) {
        (Some(s), Some(t), Some(e)) => (s.trim(), t.trim(), e),
        _ => return None,
    };

    let market_type =
        match shared::markets::resolve_market_type_or_exchange_default(eid, context_market_type) {
            Ok(market_type) => market_type,
            Err(e) => {
                let mut root = serde_json::Map::new();
                root.insert(
                    "meta".to_string(),
                    serde_json::json!({
                        "symbol": sym,
                        "timeframe": tf,
                        "exchange_id": eid,
                        "error": e.to_string(),
                    }),
                );
                root.insert(
                    "market_by_symbol".to_string(),
                    serde_json::json!({ "error": e.to_string() }),
                );
                return Some(serde_json::Value::Object(root));
            }
        };
    let market_type_str = market_type.as_str();

    let mut root = serde_json::Map::new();
    root.insert(
        "meta".to_string(),
        serde_json::Value::Object(precomputed_meta_object(sym, tf, eid, market_type_str)),
    );

    let effective_intervals = effective_candle_intervals(precompute_config);
    root.insert(
        "market_by_symbol".to_string(),
        precomputed_market_by_symbol_json(sym, eid, market_type_str).await,
    );
    root.insert(
        "live_ticker".to_string(),
        precomputed_live_ticker_json(
            sym,
            eid,
            market_type,
            precompute_config,
            live_feeds.ticker_state,
        )
        .await,
    );

    let mut sections = PrecomputedOhlcSections::new();
    precomputed_append_exchange_catalog(&mut root);

    let mut perf = PrecomputedPerfWindows::new();
    for &interval in &effective_intervals {
        precomputed_fetch_interval(
            sym,
            eid,
            interval,
            market_type_str,
            precompute_config,
            &mut sections,
            &mut perf,
        )
        .await;
    }
    precomputed_append_current_value(
        sym,
        eid,
        tf,
        market_type_str,
        precompute_config,
        &mut sections,
    )
    .await;
    sections.insert_into_root(&mut root);

    if precompute_config.is_none_or(|c| c.blocks.core.include_trends) {
        precomputed_fill_missing_trend_windows(sym, eid, market_type_str, &mut perf).await;
        precomputed_append_trends(&mut root, &perf);
    }

    if precompute_config.is_none_or(|c| c.blocks.core.include_performance_panel) {
        precomputed_append_performance_panel(sym, eid, market_type_str, &mut perf).await;
        if let Some(json) = perf.panel_1d {
            root.insert("performance".to_string(), json);
        }
    }

    if precompute_config.is_some_and(|c| c.blocks.feed.include_order_book) {
        root.insert(
            "order_book".to_string(),
            precomputed_order_book_json(
                sym,
                eid,
                market_type,
                live_feeds.order_book_state,
                live_feeds.order_book_registry,
            )
            .await,
        );
    }

    Some(serde_json::Value::Object(root))
}

/// Builds the "current symbol/timeframe/exchange" line prepended to finance tool block when context is present.
fn finance_context_line(
    context_symbol: Option<&str>,
    context_timeframe: Option<&str>,
    context_exchange_id: Option<u64>,
) -> String {
    match (context_symbol, context_timeframe, context_exchange_id) {
        (Some(sym), tf_opt, Some(eid)) => {
            let tf_part = tf_opt.map_or(String::new(), |tf| format!(" Timeframe: {tf}."));
            format!(
                "Current symbol: {sym}. Exchange_id: {eid}.{tf_part} All tool results below are for this symbol and exchange.\n\n"
            )
        }
        (Some(sym), _, _) => {
            format!("Current symbol: {sym}. All tool results below are for this symbol.\n\n")
        }
        _ => String::new(),
    }
}

#[allow(clippy::future_not_send)]
async fn finish_stream(session: &mut actix_ws::Session) {
    let _ = session.text(send_done()).await;
}

const PRECOMPUTED_JSON_IN_USER_MSG_MARKER: &str =
    "Precomputed market data JSON for this request follows";

/// Intro text prepended before the precomputed JSON blob; reflects actual payload and scope.
fn precomputed_json_intro(pre: &serde_json::Value) -> String {
    let obj = pre.as_object();
    let section = |key: &str| -> bool {
        obj.and_then(|o| o.get(key)).is_some_and(|v| match v {
            serde_json::Value::Object(m) => !m.is_empty(),
            serde_json::Value::Array(a) => !a.is_empty(),
            serde_json::Value::Null => false,
            _ => true,
        })
    };
    let mut parts = vec![
        "meta".to_string(),
        "market_by_symbol".to_string(),
        "exchanges".to_string(),
        "intervals".to_string(),
    ];
    if section("live_ticker") {
        parts.push("live_ticker".to_string());
    }
    if section("ohlc") {
        parts.push("ohlc".to_string());
    }
    if section("indicators") {
        parts.push("indicators".to_string());
    }
    if section("ranges") {
        parts.push("ranges".to_string());
    }
    if section("trends") {
        parts.push("trends".to_string());
    }
    if section("performance") {
        parts.push("performance".to_string());
    }
    if section("order_book") {
        parts.push("order_book".to_string());
    }
    let sections_list = parts.join(", ");
    format!(
        "\n\nPrecomputed market data JSON for this request follows. \
         Present sections: {sections_list}. Omitted keys were not requested. \
         Interval chips send full history; when Current value is checked on a row, `ohlc.current_value` or `indicators.current_value` holds the latest reading. \
         Units: performance period returns (timeframe/pct) and trend change_pct are percentages; \
         OHLC, MACD, and volume fields are price or volume units; RSI and MFI are 0–100 indexes; \
         order_book quantities are base-asset size at each price level.\n"
    )
}

fn user_message_already_has_precomputed_json(content: &str) -> bool {
    content.contains(PRECOMPUTED_JSON_IN_USER_MSG_MARKER)
}

/// Removes precomputed market JSON block from user content (chat phase only).
fn strip_precomputed_json_from_content(content: &str) -> String {
    let Some(marker_idx) = content.find(PRECOMPUTED_JSON_IN_USER_MSG_MARKER) else {
        return content.to_string();
    };
    let start = content[..marker_idx].rfind("\n\n").unwrap_or(marker_idx);
    let Some(brace_rel) = content[marker_idx..].find('{') else {
        return content.to_string();
    };
    let json_start = marker_idx + brace_rel;
    let Some(json_str) = extract_balanced_json_object(content, json_start) else {
        return content.to_string();
    };
    let mut end = json_start + json_str.len();
    // Drop at most one newline after JSON; do not consume blank lines before a `---` section.
    if end < content.len() && content.as_bytes()[end] == b'\n' {
        end += 1;
    }
    let mut out = String::new();
    out.push_str(&content[..start]);
    out.push_str(&content[end..]);
    collapse_extra_blank_lines(&out)
}

const PATTERN_CANDIDATES_JSON_PREAMBLE: &str =
    "Outputting JSON for downstream pattern-recognition tools:";
const MAX_PATTERN_CANDIDATES_STRIP_PASSES: usize = 32;
const MAX_FENCED_CODE_BLOCKS: usize = 64;

/// Removes fenced or bare `pattern_candidates` JSON from content (chat phase only).
fn strip_pattern_candidates_json_from_content(content: &str) -> String {
    let mut out = content.to_string();
    for _ in 0..MAX_PATTERN_CANDIDATES_STRIP_PASSES {
        let Some((start, end)) = find_pattern_candidates_removable_range(&out) else {
            break;
        };
        let mut result = String::new();
        result.push_str(&out[..start]);
        result.push_str(&out[end..]);
        out = collapse_extra_blank_lines(&result);
    }
    out
}

fn find_pattern_candidates_removable_range(content: &str) -> Option<(usize, usize)> {
    if let Some((start, end)) = find_fenced_pattern_candidates_range(content) {
        return Some((start, end));
    }
    let json_str = extract_json_object_with_key(content, "pattern_candidates")?;
    let key_idx = content.rfind("\"pattern_candidates\"")?;
    let start = content[..key_idx].rfind('{')?;
    let end = start + json_str.len();
    Some((start, end))
}

fn find_fenced_pattern_candidates_range(content: &str) -> Option<(usize, usize)> {
    let mut search_from = 0usize;
    for _ in 0..MAX_FENCED_CODE_BLOCKS {
        let Some(rel) = content[search_from..].find("```") else {
            break;
        };
        let fence_start = search_from + rel;
        let after = &content[fence_start + 3..];
        let lang_end = after.find('\n').unwrap_or(after.len());
        let body_start = fence_start + 3 + lang_end;
        let rest = content.get(body_start..)?;
        let end_rel = rest.find("```")?;
        let block = rest.get(..end_rel)?;
        if block.contains("pattern_candidates") {
            let fence_end = body_start + end_rel + 3;
            let trim_start = trim_pattern_candidates_preamble_start(content, fence_start);
            return Some((trim_start, fence_end));
        }
        search_from = fence_start + 3;
    }
    None
}

fn trim_pattern_candidates_preamble_start(content: &str, fence_start: usize) -> usize {
    let before = &content[..fence_start];
    if let Some(preamble_idx) = before.rfind(PATTERN_CANDIDATES_JSON_PREAMBLE) {
        return before[..preamble_idx]
            .rfind('\n')
            .map_or(preamble_idx, |i| i + 1);
    }
    before.trim_end().len()
}

fn collapse_extra_blank_lines(content: &str) -> String {
    let mut out = String::new();
    let mut prev_blank = false;
    for line in content.lines() {
        let blank = line.trim().is_empty();
        if blank {
            if !prev_blank {
                out.push('\n');
            }
            prev_blank = true;
        } else {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
            prev_blank = false;
        }
    }
    out
}

/// Strips redundant blocks from the last user message before the chat LLM call.
fn prepare_user_message_for_chat_phase(
    messages: &mut [open_trading_llm::LlmMessage],
    request_pattern_reco: bool,
) {
    let Some(user_msg) = messages
        .iter_mut()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
    else {
        return;
    };
    let mut content = strip_precomputed_json_from_content(&user_msg.content);
    if request_pattern_reco {
        content = strip_pattern_candidates_json_from_content(&content);
    }
    user_msg.content = content;
}

/// Params for the finance summary step (before chat). No `tool_results`, no persist.
struct FinanceSummaryStepParams<'a> {
    session: &'a mut actix_ws::Session,
    user_ctx: &'a str,
    request_plan: bool,
    request_pattern_reco: bool,
    context_symbol: Option<&'a str>,
    context_timeframe: Option<&'a str>,
    context_exchange_id: Option<u64>,
    precomputed_market_data: Option<&'a serde_json::Value>,
    router: &'a open_trading_llm::LlmRouter,
    provider: open_trading_llm::LlmProvider,
    finance_model: &'a str,
    screenshot_images: Option<&'a [String]>,
}

/// Runs finance in one call before chat; appends one analysis and, when `request_plan`, one plan block.
#[allow(clippy::future_not_send)]
async fn run_finance_summary_step(p: FinanceSummaryStepParams<'_>) -> FinanceSummaryOutcome {
    run_finance_summary_step_single(p).await
}

fn build_finance_user_content(
    user_ctx: &str,
    context_symbol: Option<&str>,
    context_timeframe: Option<&str>,
    context_exchange_id: Option<u64>,
    precomputed_market_data: Option<&serde_json::Value>,
    request_plan: bool,
    request_pattern_reco: bool,
) -> String {
    let context_line = finance_context_line(context_symbol, context_timeframe, context_exchange_id);
    let mut finance_user_content = String::new();
    finance_user_content.push_str(user_ctx);
    finance_user_content.push_str(&context_line);
    if let Some(pre) = precomputed_market_data
        && !user_message_already_has_precomputed_json(user_ctx)
    {
        let compact = serde_json::to_string(pre).unwrap_or_else(|_| "null".to_string());
        finance_user_content.push_str(&precomputed_json_intro(pre));
        finance_user_content.push_str(&compact);
    }
    let plan_instruction = if request_plan {
        FINANCE_USER_SUFFIX_PLAN
    } else {
        FINANCE_USER_SUFFIX_NO_PLAN
    };
    if request_pattern_reco {
        finance_user_content.push_str(finance_pattern_reco_user_suffix());
    }
    finance_user_content.push_str(plan_instruction);
    finance_user_content
}

#[allow(clippy::future_not_send)]
async fn emit_finance_llm_content(
    session: &mut actix_ws::Session,
    provider: &str,
    finance_model: &str,
    content: &str,
) -> (String, bool) {
    if content.is_empty() {
        let msg =
            format!("Finance analysis returned empty content from {provider}/{finance_model}.");
        warn!(
            step = "finance_summary_empty",
            provider = %provider,
            finance_model = %finance_model,
            "Finance summary step returned empty content"
        );
        let _ = session.text(send_chunk(&msg)).await;
        (String::new(), true)
    } else {
        let _ = session.text(send_chunk(content)).await;
        (content.to_string(), false)
    }
}

#[allow(clippy::future_not_send)]
async fn run_finance_summary_step_single(p: FinanceSummaryStepParams<'_>) -> FinanceSummaryOutcome {
    let finance_user_content = build_finance_user_content(
        p.user_ctx,
        p.context_symbol,
        p.context_timeframe,
        p.context_exchange_id,
        p.precomputed_market_data,
        p.request_plan,
        p.request_pattern_reco,
    );
    let user_msg = p.screenshot_images.map_or_else(
        || open_trading_llm::LlmMessage::user(finance_user_content.clone()),
        |imgs| {
            open_trading_llm::LlmMessage::user_with_images(
                finance_user_content.clone(),
                imgs.to_vec(),
            )
        },
    );
    let finance_messages = [
        open_trading_llm::LlmMessage::system(finance_engine_system_prompt()),
        user_msg,
    ];
    let finance_estimate =
        open_trading_llm::estimate_messages_input_tokens(p.finance_model, &finance_messages);
    emit_phase_status(
        p.session,
        "finance",
        p.finance_model,
        &p.provider,
        Some(finance_estimate.total_tokens),
        None,
    )
    .await;
    write_finance_llm_logs(
        &p.provider,
        p.finance_model,
        p.precomputed_market_data,
        &finance_user_content,
    );
    info!(
        step = "finance_summary_step",
        finance_model = %p.finance_model,
        "llm_workflow"
    );
    let mut out = String::new();
    let llm_failed = match p
        .router
        .chat(&p.provider, &finance_messages, None, p.finance_model)
        .await
    {
        Ok(finance_response) => {
            let usage_tokens = finance_response.usage.map(|u| u.prompt_tokens);
            info!(
                step = "finance_token_usage",
                estimate = finance_estimate.total_tokens,
                provider_usage = ?usage_tokens,
                "llm_workflow"
            );
            emit_phase_status(
                p.session,
                "finance",
                p.finance_model,
                &p.provider,
                Some(finance_estimate.total_tokens),
                usage_tokens,
            )
            .await;
            let content = finance_response.message.content.trim();
            let (block, failed) =
                emit_finance_llm_content(p.session, &p.provider, p.finance_model, content).await;
            out = block;
            failed
        }
        Err(e) => {
            let msg = llm_error_display(&e);
            warn!(
                error = %llm_error_log_display(&e),
                "Finance summary step: single call failed"
            );
            let _ = p
                .session
                .text(send_chunk(&format!("Finance analysis failed: {msg}")))
                .await;
            true
        }
    };
    let pattern_candidates = if p.request_pattern_reco {
        parse_pattern_candidates_from_finance_content(&out)
    } else {
        Vec::new()
    };
    FinanceSummaryOutcome {
        block: out,
        pattern_candidates,
        llm_failed,
    }
}

#[allow(clippy::future_not_send)]
async fn finish_tools_chat_success(
    session: &mut actix_ws::Session,
    params: RunToolsParams<'_>,
    response: open_trading_llm::LlmResponse,
) {
    let RunToolsParams {
        provider,
        messages,
        chat_model,
        request_plan,
        chat_input_tokens,
        illustration_after_chat,
        ..
    } = params;
    let chat_content = response.message.content.trim();
    if !chat_content.is_empty()
        && block_turn_on_output_guard(
            session,
            chat_model,
            &provider,
            chat_input_tokens,
            chat_content,
        )
        .await
    {
        return;
    }
    if !chat_content.is_empty() && session.text(send_chunk(chat_content)).await.is_err() {
        return;
    }
    if chat_content.is_empty() {
        warn!(
            step = "tools_chat_empty",
            chat_model = %chat_model,
            "LLM chat_with_tools response empty"
        );
        info!(step = "tools_chat_done", chat_empty = true, "llm_workflow");
        let msg = format_no_response_message(
            &provider,
            chat_model,
            Some("the model returned empty content"),
        );
        emit_chat_phase_error(session, chat_model, &provider, chat_input_tokens, &msg).await;
        return;
    }
    info!(step = "tools_chat_done", chat_empty = false, "llm_workflow");
    let usage_tokens = response.usage.map(|u| u.prompt_tokens);
    info!(
        step = "chat_token_usage",
        estimate = ?chat_input_tokens,
        provider_usage = ?usage_tokens,
        "llm_workflow"
    );
    if usage_tokens.is_some() || chat_input_tokens.is_some() {
        emit_phase_status(
            session,
            "chat",
            chat_model,
            &provider,
            chat_input_tokens,
            usage_tokens,
        )
        .await;
    }
    if request_plan && let Some(plan) = resolve_plan_from_messages(messages, chat_content) {
        let _ = session.text(send_plan(&plan)).await;
    }
    finish_chat_with_optional_illustration(session, illustration_after_chat).await;
}

#[allow(clippy::future_not_send)]
async fn run_tools_path(session: &mut actix_ws::Session, params: RunToolsParams<'_>) {
    info!(
        step = "tools_chat_calling",
        chat_model = %params.chat_model,
        finance_model = %params.finance_model,
        request_plan = params.request_plan,
        max_tool_rounds = MAX_TOOL_ROUNDS,
        "llm_workflow"
    );
    match open_trading_llm::chat_with_tools(
        params.router,
        params.provider.clone(),
        params.messages,
        params.chat_model,
        Some(params.tools_provider),
        MAX_TOOL_ROUNDS,
    )
    .await
    {
        Ok((response, _final_messages)) => {
            finish_tools_chat_success(session, params, response).await;
        }
        Err(e) => {
            let msg = llm_error_display(&e);
            warn!(
                step = "tools_chat_error",
                error = %llm_error_log_display(&e),
                "LLM chat_with_tools error"
            );
            info!(
                error = %llm_error_log_display(&e),
                "LLM chat_with_tools error"
            );
            emit_chat_phase_error(
                session,
                params.chat_model,
                &params.provider,
                params.chat_input_tokens,
                &msg,
            )
            .await;
        }
    }
}

#[allow(clippy::future_not_send)]
async fn run_tools_session(
    session: &mut actix_ws::Session,
    mut msg_stream: AggregatedMessageStream,
    params: RunToolsParams<'_>,
) {
    let mut tools_fut = Box::pin(run_tools_path(session, params));
    let cancel_fut = async move {
        while let Some(msg) = msg_stream.next().await {
            if matches!(msg, Ok(AggregatedMessage::Close(_)) | Err(_)) {
                break;
            }
        }
    };
    tokio::select! {
        () = &mut tools_fut => {}
        () = cancel_fut => {}
    }
}

struct RunStreamPathParams<'a, S> {
    session: &'a mut actix_ws::Session,
    stream: S,
    chat_provider: &'a str,
    chat_model: &'a str,
    request_plan: bool,
    messages: &'a [open_trading_llm::LlmMessage],
    input_tokens: Option<u32>,
    illustration_after_chat: Option<&'a PatternIllustrationJob>,
}

#[allow(clippy::future_not_send)]
async fn run_stream_path<S>(p: RunStreamPathParams<'_, S>)
where
    S: Stream<Item = Result<open_trading_llm::ChatStreamItem, open_trading_llm::LlmError>> + Unpin,
{
    let RunStreamPathParams {
        session,
        mut stream,
        chat_provider,
        chat_model,
        request_plan,
        messages,
        input_tokens,
        illustration_after_chat,
    } = p;
    let mut chunk_count: usize = 0;
    let mut full_content = String::new();
    let mut usage_input_tokens: Option<u32> = None;
    while let Some(result) = stream.next().await {
        match result {
            Ok(open_trading_llm::ChatStreamItem::Content(content)) => {
                if !content.is_empty() {
                    chunk_count += 1;
                    full_content.push_str(&content);
                    if session.text(send_chunk(&content)).await.is_err() {
                        return;
                    }
                }
            }
            Ok(open_trading_llm::ChatStreamItem::Usage(usage)) => {
                usage_input_tokens = Some(usage.prompt_tokens);
            }
            Err(e) => {
                let msg = llm_error_display(&e);
                info!(error = %llm_error_log_display(&e), "LLM stream error");
                emit_chat_phase_error(session, chat_model, chat_provider, input_tokens, &msg).await;
                return;
            }
        }
    }
    if chunk_count == 0 {
        warn!(
            step = "stream_empty",
            chat_model = %chat_model,
            "LLM stream ended with no content"
        );
        info!("LLM stream ended with no content");
        let msg = format_no_response_message(
            chat_provider,
            chat_model,
            Some("the model returned empty content"),
        );
        emit_chat_phase_error(session, chat_model, chat_provider, input_tokens, &msg).await;
    } else {
        if block_turn_on_output_guard(
            session,
            chat_model,
            chat_provider,
            input_tokens,
            &full_content,
        )
        .await
        {
            return;
        }
        if usage_input_tokens.is_some() || input_tokens.is_some() {
            emit_phase_status(
                session,
                "chat",
                chat_model,
                chat_provider,
                input_tokens,
                usage_input_tokens,
            )
            .await;
        }
        if request_plan && let Some(plan) = resolve_plan_from_messages(messages, &full_content) {
            let _ = session.text(send_plan(&plan)).await;
        }
        finish_chat_with_optional_illustration(session, illustration_after_chat).await;
    }
}

#[allow(clippy::future_not_send)]
async fn run_oneshot_path(session: &mut actix_ws::Session, params: RunOneshotParams<'_>) {
    let RunOneshotParams {
        router,
        provider,
        messages,
        chat_model,
        request_plan,
        input_tokens,
        illustration_after_chat,
    } = params;
    match router.chat(&provider, messages, None, chat_model).await {
        Ok(response) => {
            let usage_input_tokens = response.usage.map(|u| u.prompt_tokens);
            if usage_input_tokens.is_some() || input_tokens.is_some() {
                emit_phase_status(
                    session,
                    "chat",
                    chat_model,
                    &provider,
                    input_tokens,
                    usage_input_tokens,
                )
                .await;
            }
            let content = response.message.content.trim();
            if !content.is_empty()
                && block_turn_on_output_guard(session, chat_model, &provider, input_tokens, content)
                    .await
            {
                return;
            }
            if !content.is_empty() && session.text(send_chunk(content)).await.is_err() {
                return;
            }
            if content.is_empty() {
                warn!(
                    step = "non_stream_empty",
                    chat_model = %chat_model,
                    "LLM non-stream response empty"
                );
                info!("LLM non-stream response was empty");
                let msg = format_no_response_message(
                    &provider,
                    chat_model,
                    Some("the model returned empty content"),
                );
                emit_chat_phase_error(session, chat_model, &provider, input_tokens, &msg).await;
            } else {
                if request_plan && let Some(plan) = resolve_plan_from_messages(messages, content) {
                    let _ = session.text(send_plan(&plan)).await;
                }
                finish_chat_with_optional_illustration(session, illustration_after_chat).await;
            }
        }
        Err(e) => {
            let msg = llm_error_display(&e);
            info!(error = %llm_error_log_display(&e), "LLM chat error");
            emit_chat_phase_error(session, chat_model, &provider, input_tokens, &msg).await;
        }
    }
}

/// Exchange feed state cloned into the LLM WebSocket session.
#[derive(Clone)]
struct LlmExchangeFeedState {
    ticker_state: std::sync::Arc<open_trading_exchange::TickerState>,
    order_book_state: std::sync::Arc<open_trading_exchange::OrderBookState>,
    order_book_registry: std::sync::Arc<open_trading_exchange::OrderBookSubscriptionRegistry>,
}

/// Builds precomputed market JSON and appends it to the last user message. Returns `request_plan` and `request_pattern_reco` from context.
#[allow(clippy::future_not_send)]
async fn build_market_and_plan_data(
    req: &LlmChatRequest,
    exchange_feeds: &LlmExchangeFeedState,
    messages: &mut [open_trading_llm::LlmMessage],
    _use_finance_layer: bool,
) -> (Option<serde_json::Value>, bool, bool) {
    let precomputed_market = build_precomputed_market_json(
        req.context.as_ref().and_then(|c| c.symbol.as_deref()),
        req.context.as_ref().and_then(|c| c.timeframe.as_deref()),
        req.context.as_ref().and_then(|c| c.exchange_id),
        req.context.as_ref().and_then(|c| c.market_type.as_deref()),
        req.context
            .as_ref()
            .and_then(|c| c.precompute_config.as_ref()),
        PrecomputeLiveFeeds {
            ticker_state: Some(&exchange_feeds.ticker_state),
            order_book_state: Some(&exchange_feeds.order_book_state),
            order_book_registry: Some(&exchange_feeds.order_book_registry),
        },
    )
    .await;

    let request_plan = req
        .context
        .as_ref()
        .and_then(|c| c.request_plan)
        .unwrap_or(false);

    let request_pattern_reco = has_pattern_reco_request(req.context.as_ref());

    if let Some(user_msg) = messages
        .iter_mut()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
    {
        let reco_follows = request_plan && request_pattern_reco;
        let turn_lines = if reco_follows {
            "This turn: request_plan = true.\nThis turn: request_pattern_reco = true.\nThis turn: reco_follows_finance_plan = true.".to_string()
        } else {
            format!(
                "This turn: request_plan = {}.\nThis turn: request_pattern_reco = {}.",
                if request_plan { "true" } else { "false" },
                if request_pattern_reco {
                    "true"
                } else {
                    "false"
                },
            )
        };
        let already_has_turn_flags = user_msg.content.contains("This turn: request_plan = true.")
            || user_msg
                .content
                .contains("This turn: request_plan = false.")
            || user_msg
                .content
                .contains("This turn: request_pattern_reco = true.")
            || user_msg
                .content
                .contains("This turn: request_pattern_reco = false.");
        if !already_has_turn_flags {
            let mut new_content = String::new();
            new_content.push_str(&turn_lines);
            new_content.push_str("\n\n");
            new_content.push_str(&user_msg.content);
            user_msg.content = new_content;
        }
    }

    if let Some(pre) = precomputed_market.as_ref()
        && let Some(user_msg) = messages
            .iter_mut()
            .rev()
            .find(|m| m.role == open_trading_llm::LlmRole::User)
    {
        let compact = serde_json::to_string(pre).unwrap_or_else(|_| "null".to_string());
        let intro = precomputed_json_intro(pre);
        let _ = writeln!(&mut user_msg.content, "{intro}");
        let _ = writeln!(&mut user_msg.content, "{compact}");
    }

    (precomputed_market, request_plan, request_pattern_reco)
}

/// Resolves screenshot images from last user message or context, optionally strips for finance; returns (`screenshot_images`, `vision_model`, `will_run_vision`).
fn resolve_screenshots_and_vision_decision(
    messages: &mut [open_trading_llm::LlmMessage],
    req: &LlmChatRequest,
    vision_model: &str,
    use_finance_layer: bool,
) -> (Option<Vec<String>>, String, bool) {
    let from_message = messages
        .iter()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
        .and_then(|m| m.images.as_ref())
        .map(|imgs| imgs.base64.clone());

    let context_images = req
        .context
        .as_ref()
        .and_then(|c| c.screenshot_images.as_ref())
        .filter(|i| !i.is_empty())
        .cloned();

    let context_count = req
        .context
        .as_ref()
        .and_then(|c| c.screenshot_images.as_ref())
        .map_or(0, Vec::len);
    let from_msg_count = from_message.as_ref().map_or(0, Vec::len);

    let screenshot_images: Option<Vec<String>> =
        if from_message.as_ref().is_some_and(|i| !i.is_empty()) {
            from_message
        } else if context_images.as_ref().is_some_and(|i| !i.is_empty()) {
            if let Some(last_user) = messages
                .iter_mut()
                .rev()
                .find(|m| m.role == open_trading_llm::LlmRole::User)
            {
                last_user.images = Some(open_trading_llm::LlmMessageImages {
                    base64: context_images.as_ref().unwrap().clone(),
                });
            }
            context_images
        } else {
            None
        };

    let client_image_count = req
        .context
        .as_ref()
        .and_then(|c| c.image_count)
        .map(|n| n as usize);
    let resolved_len = screenshot_images.as_ref().map_or(0, Vec::len);
    if let Some(expected) = client_image_count
        && resolved_len != expected
    {
        tracing::warn!(
            step = "vision_reconcile",
            client_image_count = expected,
            resolved_count = resolved_len,
            "image_count mismatch"
        );
    }

    info!(
        step = "vision_input",
        context_screenshot_count = context_count,
        client_image_count = ?client_image_count,
        last_user_has_images = from_msg_count,
        resolved_count = resolved_len,
        "llm_workflow"
    );

    if use_finance_layer
        && let Some(user_msg) = messages
            .iter_mut()
            .rev()
            .find(|m| m.role == open_trading_llm::LlmRole::User)
    {
        user_msg.images = None;
    }

    let vision_model = vision_model.trim().to_string();
    let will_run_vision = screenshot_images
        .as_ref()
        .is_some_and(|i| !i.is_empty() && !vision_model.is_empty());
    (screenshot_images, vision_model, will_run_vision)
}

async fn run_pattern_vision_after_finance(
    p: PatternVisionAfterFinanceParams<'_>,
) -> (bool, Option<PatternIllustrationJob>) {
    if !p.request_pattern_reco {
        return (true, None);
    }
    if p.vision_model.is_empty() {
        warn!(
            step = "pattern_vision_skipped",
            reason = "empty_vision_model",
            "pattern reco requested but no vision model configured"
        );
        return (true, None);
    }
    let pattern_images = resolve_pattern_vision_images(
        p.request_pattern_reco,
        p.pattern_images,
        p.all_screenshot_images,
    );
    if pattern_images.is_empty() {
        warn!(
            step = "pattern_vision_skipped",
            reason = "no_screenshots",
            "pattern reco requested but no screenshots available"
        );
        return (true, None);
    }
    let pattern_entries = pattern_entries_for_vision_images(
        &pattern_images,
        p.pattern_entries,
        p.all_screenshot_entries,
        p.all_screenshot_images,
    );
    if !p.use_finance_layer {
        info!(
            step = "pattern_vision_degraded_no_finance",
            "llm_workflow pattern vision running without finance candidates"
        );
    } else if p.finance_candidates.is_empty() {
        warn!(
            step = "pattern_candidates_empty",
            "llm_workflow finance returned no pattern_candidates JSON"
        );
    } else {
        info!(
            step = "pattern_candidates_ready",
            count = p.finance_candidates.len(),
            "llm_workflow"
        );
    }
    let pattern_vision_model = resolve_pattern_vision_model(&p.provider_enum, p.vision_model);
    if pattern_vision_model != p.vision_model {
        info!(
            step = "pattern_vision_model_mapped",
            requested = %p.vision_model,
            resolved = %pattern_vision_model,
            "llm_workflow"
        );
    }
    let finance_plan = if p.request_plan && p.request_pattern_reco {
        extract_finance_block(&last_user_content(p.messages)).and_then(parse_plan_from_content)
    } else {
        None
    };
    let outcome = run_pattern_recognition_step(PatternRecognitionStepParams {
        session: p.session,
        screenshot_images: &pattern_images,
        screenshot_image_entries: pattern_entries.as_deref(),
        ctx: p.ctx,
        context_symbol: p.ctx.and_then(|c| c.symbol.as_deref()),
        context_timeframe: p.ctx.and_then(|c| c.timeframe.as_deref()),
        context_exchange_id: p.ctx.and_then(|c| c.exchange_id),
        finance_candidates: p.finance_candidates,
        finance_plan: finance_plan.as_ref(),
        router: p.router,
        provider: p.provider_enum,
        vision_model: &pattern_vision_model,
        chart_viewport: p.ctx.and_then(|c| c.chart_viewport.as_ref()),
    })
    .await;
    let Some(outcome) = outcome else {
        return (true, None);
    };
    let illustration_job = build_pattern_illustration_job(p.ctx, &outcome, &pattern_images);
    let block = format_pattern_detection_for_context(
        &outcome.detection,
        outcome.parse_ok,
        outcome.vision_error.as_deref(),
        outcome.parse_error.as_deref(),
    );
    append_pattern_detection_to_last_user_message(p.messages, &block);
    (outcome.vision_error.is_none(), illustration_job)
}

fn log_generic_vision_decision(
    will_run_generic_vision: bool,
    vision_model: &str,
    generic_image_count: usize,
    pattern_image_count: usize,
) {
    if will_run_generic_vision {
        info!(
            step = "vision_run",
            vision_model = %vision_model,
            image_count = generic_image_count,
            pattern_image_count,
            "llm_workflow"
        );
    } else if generic_image_count == 0 {
        info!(
            step = "vision_skip",
            reason = if pattern_image_count > 0 {
                "no_user_screenshots"
            } else {
                "no_screenshot_images"
            },
            pattern_image_count,
            "llm_workflow"
        );
    } else if vision_model.is_empty() {
        info!(
            step = "vision_skip",
            reason = "vision_model_empty",
            generic_image_count,
            "llm_workflow"
        );
    }
}

async fn run_generic_vision_from_split(
    session: &mut actix_ws::Session,
    messages: &mut [open_trading_llm::LlmMessage],
    split: &ScreenshotAttachmentSplit,
    ctx: Option<&crate::routes::handlers::llm::LlmChatContext>,
    router: &open_trading_llm::LlmRouter,
    provider_enum: open_trading_llm::LlmProvider,
    vision_model: &str,
) -> VisionStepOutcome {
    let generic_images = split.generic_images.clone();
    let generic_entries =
        screenshot_entries_for_images(&split.generic_images, &split.generic_entries);
    run_vision_step(
        session,
        messages,
        VisionStepParams {
            screenshot_images: Some(generic_images),
            screenshot_image_entries: generic_entries,
            context_symbol: ctx.and_then(|c| c.symbol.as_deref()),
            context_timeframe: ctx.and_then(|c| c.timeframe.as_deref()),
            context_exchange_id: ctx.and_then(|c| c.exchange_id),
            router,
            provider: provider_enum,
            vision_model,
        },
    )
    .await
}

/// Emits vision phase status before generic vision when screenshots are present.
async fn emit_generic_vision_phase_if_needed(
    session: &mut actix_ws::Session,
    will_run: bool,
    vision_model: &str,
    vision_provider: &str,
    generic_images: &[String],
) {
    if !will_run {
        return;
    }
    let vision_estimate = open_trading_llm::estimate_messages_input_tokens(
        vision_model,
        &[
            open_trading_llm::LlmMessage::system(vision_summary_system_prompt()),
            open_trading_llm::LlmMessage::user_with_images("", generic_images.to_vec()),
        ],
    );
    emit_phase_status(
        session,
        "vision",
        vision_model,
        vision_provider,
        Some(vision_estimate.total_tokens),
        None,
    )
    .await;
}

/// Captures screenshot images from the last user message or from request context, optionally strips them when finance layer is used, runs vision step when applicable.
async fn prepare_screenshots_and_vision(
    session: &mut actix_ws::Session,
    messages: &mut [open_trading_llm::LlmMessage],
    req: &LlmChatRequest,
    router: &open_trading_llm::LlmRouter,
    vision_provider_enum: open_trading_llm::LlmProvider,
    resolved_vision_model: &str,
    use_finance_layer: bool,
) -> VisionPipelineOutcome {
    info!(
        step = "prepare_screenshots_and_vision",
        vision_provider = %vision_provider_enum,
        use_finance_layer, "llm_workflow"
    );

    let (screenshot_images, vision_model, will_run_vision) =
        resolve_screenshots_and_vision_decision(
            messages,
            req,
            resolved_vision_model,
            use_finance_layer,
        );

    let ctx = req.context.as_ref();
    let entries = ctx.and_then(|c| c.screenshot_image_entries.as_deref());
    let split = screenshot_images
        .as_ref()
        .map(|imgs| split_screenshot_attachments(imgs, entries));
    let pattern_image_count = split.as_ref().map_or(0, |s| s.pattern_images.len());
    let generic_image_count = split.as_ref().map_or(0, |s| s.generic_images.len());
    let will_run_generic_vision = will_run_vision && generic_image_count > 0;

    log_generic_vision_decision(
        will_run_generic_vision,
        &vision_model,
        generic_image_count,
        pattern_image_count,
    );
    if let Some(ref s) = split
        && will_run_generic_vision
    {
        emit_generic_vision_phase_if_needed(
            session,
            true,
            &vision_model,
            &vision_provider_enum,
            &s.generic_images,
        )
        .await;
    }
    let result = if will_run_generic_vision {
        if let Some(ref s) = split {
            Some(
                run_generic_vision_from_split(
                    session,
                    messages,
                    s,
                    ctx,
                    router,
                    vision_provider_enum,
                    &vision_model,
                )
                .await,
            )
        } else {
            None
        }
    } else if vision_model.is_empty() {
        split
            .as_ref()
            .map(|s| VisionStepOutcome {
                screenshot_images: Some(s.generic_images.clone()),
                llm_failed: false,
            })
            .filter(|o| {
                o.screenshot_images
                    .as_ref()
                    .is_some_and(|imgs| !imgs.is_empty())
            })
    } else {
        None
    };
    let generic_vision_failed = result.as_ref().is_some_and(|outcome| outcome.llm_failed);
    let screenshot_images = result.and_then(|outcome| outcome.screenshot_images);
    let (pattern_images, pattern_entries) = split.map_or((Vec::new(), Vec::new()), |s| {
        (s.pattern_images, s.pattern_entries)
    });
    let all_screenshot_images = screenshot_images.clone().unwrap_or_default();
    info!(
        step = "vision_done",
        generic_vision_ran = will_run_generic_vision,
        generic_vision_failed,
        pattern_image_count,
        generic_image_count,
        all_screenshot_count = all_screenshot_images.len(),
        screenshot_images_passed_through = screenshot_images.is_some(),
        "llm_workflow"
    );
    VisionPipelineOutcome {
        screenshot_images,
        all_screenshot_images,
        pattern_images,
        pattern_entries,
        vision_model,
        generic_vision_failed,
    }
}

/// Logs `request_received` and one `llm_request` line with symbol, `exchange_id`, exchange label.
fn log_llm_request_received(req: &LlmChatRequest) {
    let ctx = req.context.as_ref();
    info!(
        step = "request_received",
        provider = ?req.provider,
        model = %req.model,
        conversation_id = ?req.conversation_id,
        message_len = req.message.as_deref().map_or(0, str::len),
        messages_count = req.messages_count(),
        context_screenshot_count = ctx.and_then(|c| c.screenshot_images.as_ref()).map_or(0, Vec::len),
        context_vision_model = ?ctx.and_then(|c| c.vision_model.as_deref()),
        context_finance_model = ?ctx.and_then(|c| c.finance_model.as_deref()),
        context_request_plan = ?ctx.and_then(|c| c.request_plan),
        context_sentiment = ?ctx.and_then(|c| c.user_sentiment.as_deref()),
        context_symbol = ?ctx.and_then(|c| c.symbol.as_deref()),
        context_exchange_id = ?ctx.and_then(|c| c.exchange_id),
        context_timeframe = ?ctx.and_then(|c| c.timeframe.as_deref()),
        "llm_workflow"
    );
    if let Some(c) = ctx {
        let symbol = c.symbol.as_deref().unwrap_or("none");
        let exchange_id = c
            .exchange_id
            .map_or_else(|| "none".to_string(), |eid| eid.to_string());
        let exchange_label = c
            .exchange
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(
                || {
                    c.exchange_id
                        .and_then(Exchange::from_id)
                        .map_or_else(|| exchange_id.clone(), |ex| ex.label().to_string())
                },
                String::from,
            );
        info!(
            step = "llm_request",
            symbol = symbol,
            exchange_id = %exchange_id,
            exchange_label = %exchange_label,
            "llm_workflow request symbol exchange"
        );
    }
}

/// Runs the stream session: read request, build router, stream or one-shot (or `chat_with_tools` when `mcp_client` set), send frames.
#[allow(clippy::future_not_send)]
async fn run_llm_stream_session(
    mut session: actix_ws::Session,
    mut msg_stream: AggregatedMessageStream,
    exchange_feeds: LlmExchangeFeedState,
    mcp_client: Option<std::sync::Arc<open_trading_llm::McpClient>>,
    db: DatabaseConnection,
    session_user_id: String,
) {
    info!(step = "stream_session_started", "llm_workflow");
    let Some(mut req) = read_request(&mut msg_stream, &mut session).await else {
        info!(step = "stream_session_no_request", "llm_workflow");
        return;
    };

    log_llm_request_received(&req);

    let Ok(()) = build_rewrite_request(&mut req, &db, &mut session, &session_user_id).await else {
        let _ = session.close(None).await;
        return;
    };

    info!(
        step = "request_rewrite",
        conversation_mode = req.conversation_id.is_some(),
        messages_count = req.messages_count(),
        "llm_workflow"
    );

    let span = info_span!("llm_chat_stream").entered();
    let chat_provider = req.provider.as_deref().unwrap_or("ollama");

    let (mut messages, router, routing) = match build_messages_and_router(&req) {
        Ok(x) => x,
        Err(e) => {
            let msg = match &e {
                ApiError::BadRequest(s) => s.clone(),
                _ => e.to_string(),
            };
            info!(error = %msg, "LLM stream request rejected");
            let _ = session.text(send_error(&msg)).await;
            drop(span);
            let _ = session.close(None).await;
            return;
        }
    };

    let LlmRoleRouting {
        chat_provider: provider_enum,
        finance_provider: finance_provider_enum,
        vision_provider: vision_provider_enum,
        chat_model,
        finance_model,
        vision_model,
    } = routing;

    let last_user_has_images = messages
        .iter()
        .rev()
        .find(|m| m.role == open_trading_llm::LlmRole::User)
        .and_then(|m| m.images.as_ref())
        .is_some_and(|i| !i.base64.is_empty());
    if let Some(user_text) = req.last_user_message_text()
        && block_turn_on_input_guard(&mut session, user_text).await
    {
        drop(span);
        let _ = session.close(None).await;
        return;
    }
    info!(
        step = "build_messages",
        messages_count = messages.len(),
        chat_provider = %chat_provider,
        finance_provider = %finance_provider_enum,
        vision_provider = %vision_provider_enum,
        chat_model = %chat_model,
        finance_model = %finance_model,
        vision_model = %vision_model,
        last_user_has_images = last_user_has_images,
        "llm_workflow"
    );

    run_llm_chat_flow(
        &mut session,
        msg_stream,
        LlmChatFlowParams {
            req: &req,
            messages: &mut messages,
            router: &router,
            provider: chat_provider,
            provider_enum,
            finance_provider_enum,
            vision_provider_enum,
            chat_model,
            finance_model: &finance_model,
            vision_model: &vision_model,
            mcp_client,
            exchange_feeds,
        },
    )
    .await;
    drop(span);
    info!(step = "response_complete", "llm_workflow");
    let _ = session.close(None).await;
}

/// Parameters for running the chat flow (vision, market data, then tools or stream or one-shot).
struct LlmChatFlowParams<'a> {
    req: &'a LlmChatRequest,
    messages: &'a mut [open_trading_llm::LlmMessage],
    router: &'a open_trading_llm::LlmRouter,
    provider: &'a str,
    provider_enum: open_trading_llm::LlmProvider,
    finance_provider_enum: open_trading_llm::LlmProvider,
    vision_provider_enum: open_trading_llm::LlmProvider,
    chat_model: &'a str,
    finance_model: &'a str,
    vision_model: &'a str,
    mcp_client: Option<std::sync::Arc<open_trading_llm::McpClient>>,
    exchange_feeds: LlmExchangeFeedState,
}

/// Parameters for running the finance step and appending to the last user message.
struct FinanceStepAndAppendParams<'a> {
    session: &'a mut actix_ws::Session,
    messages: &'a mut [open_trading_llm::LlmMessage],
    request_plan: bool,
    request_pattern_reco: bool,
    context_symbol: Option<&'a str>,
    context_timeframe: Option<&'a str>,
    context_exchange_id: Option<u64>,
    precomputed_market: Option<&'a serde_json::Value>,
    router: &'a open_trading_llm::LlmRouter,
    provider_enum: open_trading_llm::LlmProvider,
    finance_model: &'a str,
    screenshot_images: Option<&'a Vec<String>>,
}

/// Runs the finance summary step when enabled and appends the result to the last user message.
#[allow(clippy::future_not_send)]
async fn run_finance_step_and_append_if_enabled(
    p: FinanceStepAndAppendParams<'_>,
) -> FinanceSummaryOutcome {
    if p.precomputed_market.is_none() || p.finance_model.trim().is_empty() {
        return FinanceSummaryOutcome {
            block: String::new(),
            pattern_candidates: Vec::new(),
            llm_failed: false,
        };
    }
    let user_ctx = last_user_content(p.messages);
    let outcome = run_finance_summary_step(FinanceSummaryStepParams {
        session: p.session,
        user_ctx: &user_ctx,
        request_plan: p.request_plan,
        request_pattern_reco: p.request_pattern_reco,
        context_symbol: p.context_symbol,
        context_timeframe: p.context_timeframe,
        context_exchange_id: p.context_exchange_id,
        precomputed_market_data: p.precomputed_market,
        router: p.router,
        provider: p.provider_enum,
        finance_model: p.finance_model,
        screenshot_images: p.screenshot_images.map(Vec::as_slice),
    })
    .await;
    if !outcome.block.is_empty() {
        write_finance_llm_summary(p.finance_model, &outcome.block);
    }
    append_finance_summary_to_last_user_message(p.messages, &outcome.block);
    outcome
}

/// Parameters for pattern vision after finance.
struct PatternVisionAfterFinanceParams<'a> {
    session: &'a mut actix_ws::Session,
    messages: &'a mut [open_trading_llm::LlmMessage],
    pattern_images: &'a [String],
    pattern_entries: &'a [crate::routes::handlers::llm::ScreenshotImageEntryDto],
    all_screenshot_images: &'a [String],
    all_screenshot_entries: Option<&'a [crate::routes::handlers::llm::ScreenshotImageEntryDto]>,
    ctx: Option<&'a crate::routes::handlers::llm::LlmChatContext>,
    router: &'a open_trading_llm::LlmRouter,
    provider_enum: open_trading_llm::LlmProvider,
    vision_model: &'a str,
    finance_candidates: &'a [PatternCandidate],
    use_finance_layer: bool,
    request_plan: bool,
    request_pattern_reco: bool,
}

/// Parameters for finance + pattern vision steps between market data and chat.
struct FinanceAndPatternPipelineParams<'a> {
    session: &'a mut actix_ws::Session,
    messages: &'a mut [open_trading_llm::LlmMessage],
    req: &'a LlmChatRequest,
    router: &'a open_trading_llm::LlmRouter,
    finance_provider_enum: open_trading_llm::LlmProvider,
    vision_provider_enum: open_trading_llm::LlmProvider,
    finance_model: &'a str,
    use_finance_layer: bool,
    vision_pipeline: &'a VisionPipelineOutcome,
    precomputed_market: Option<&'a serde_json::Value>,
    request_plan: bool,
    request_pattern_reco: bool,
    screenshot_images: Option<&'a Vec<String>>,
}

#[allow(clippy::future_not_send)]
async fn run_finance_and_pattern_pipeline(
    p: FinanceAndPatternPipelineParams<'_>,
) -> (bool, Option<PatternIllustrationJob>) {
    let pattern_candidates = if p.use_finance_layer && p.precomputed_market.is_some() {
        let outcome = run_finance_step_and_append_if_enabled(FinanceStepAndAppendParams {
            session: p.session,
            messages: p.messages,
            request_plan: p.request_plan,
            request_pattern_reco: p.request_pattern_reco,
            context_symbol: p.req.context.as_ref().and_then(|c| c.symbol.as_deref()),
            context_timeframe: p.req.context.as_ref().and_then(|c| c.timeframe.as_deref()),
            context_exchange_id: p.req.context.as_ref().and_then(|c| c.exchange_id),
            precomputed_market: p.precomputed_market,
            router: p.router,
            provider_enum: p.finance_provider_enum.clone(),
            finance_model: p.finance_model,
            screenshot_images: p.screenshot_images,
        })
        .await;
        if outcome.llm_failed {
            info!(
                step = "pipeline_abort",
                phase = "finance",
                "llm_workflow downstream phases skipped after finance LLM failure"
            );
            return (false, None);
        }
        outcome.pattern_candidates
    } else {
        Vec::new()
    };
    let (pattern_ok, illustration_job) =
        run_pattern_vision_after_finance(PatternVisionAfterFinanceParams {
            session: p.session,
            messages: p.messages,
            pattern_images: &p.vision_pipeline.pattern_images,
            pattern_entries: &p.vision_pipeline.pattern_entries,
            all_screenshot_images: &p.vision_pipeline.all_screenshot_images,
            all_screenshot_entries: p
                .req
                .context
                .as_ref()
                .and_then(|c| c.screenshot_image_entries.as_deref()),
            ctx: p.req.context.as_ref(),
            router: p.router,
            provider_enum: p.vision_provider_enum,
            vision_model: &p.vision_pipeline.vision_model,
            finance_candidates: &pattern_candidates,
            use_finance_layer: p.use_finance_layer,
            request_plan: p.request_plan,
            request_pattern_reco: p.request_pattern_reco,
        })
        .await;
    if !pattern_ok {
        info!(
            step = "pipeline_abort",
            phase = "pattern_vision",
            "llm_workflow downstream phases skipped after pattern vision LLM failure"
        );
    }
    (pattern_ok, illustration_job)
}

/// Parameters for running the chat phase (tools session, stream, or oneshot).
struct RunChatPhaseParams<'a> {
    session: &'a mut actix_ws::Session,
    msg_stream: AggregatedMessageStream,
    router: &'a open_trading_llm::LlmRouter,
    provider_enum: open_trading_llm::LlmProvider,
    messages: &'a [open_trading_llm::LlmMessage],
    chat_model: &'a str,
    finance_model: &'a str,
    mcp_client: Option<std::sync::Arc<open_trading_llm::McpClient>>,
    exchange_feeds: LlmExchangeFeedState,
    request_plan: bool,
    context_symbol: Option<&'a str>,
    context_exchange_id: Option<u64>,
    sentiment_hint: Option<String>,
    chat_input_tokens: Option<u32>,
    illustration_after_chat: Option<PatternIllustrationJob>,
    precompute_config: Option<&'a PrecomputeConfigDto>,
}

fn log_chat_skip_tools_if_needed(
    mcp_client: bool,
    provider: &str,
    chat_model: &str,
    precompute_config: Option<&PrecomputeConfigDto>,
) {
    let Some(reason) = chat_tools_skip_reason(mcp_client, provider, chat_model, precompute_config)
    else {
        return;
    };
    info!(
        step = "chat_without_mcp_tools",
        chat_model = %chat_model,
        provider = %provider,
        reason = %reason,
        "llm_workflow"
    );
    if reason == "precompute_sufficient" {
        info!(
            step = "chat_skip_tools_precompute_sufficient",
            chat_model = %chat_model,
            provider = %provider,
            "llm_workflow"
        );
    }
}

#[allow(clippy::future_not_send)]
async fn run_chat_without_tools_path(p: RunChatPhaseParams<'_>) {
    log_chat_skip_tools_if_needed(
        p.mcp_client.is_some(),
        p.provider_enum.as_str(),
        p.chat_model,
        p.precompute_config,
    );
    if let Some(stream) = p
        .router
        .chat_stream(&p.provider_enum, p.messages, p.chat_model)
    {
        let _ = p
            .session
            .text(send_status("chat_loading", p.chat_model, &p.provider_enum))
            .await;
        info!(step = "chat_stream", chat_model = %p.chat_model, "llm_workflow");
        run_stream_path(RunStreamPathParams {
            session: p.session,
            stream,
            chat_provider: &p.provider_enum,
            chat_model: p.chat_model,
            request_plan: p.request_plan,
            messages: p.messages,
            input_tokens: p.chat_input_tokens,
            illustration_after_chat: p.illustration_after_chat.as_ref(),
        })
        .await;
    } else {
        info!(step = "chat_oneshot", chat_model = %p.chat_model, "llm_workflow");
        run_oneshot_path(
            p.session,
            RunOneshotParams {
                router: p.router,
                provider: p.provider_enum,
                messages: p.messages,
                chat_model: p.chat_model,
                request_plan: p.request_plan,
                input_tokens: p.chat_input_tokens,
                illustration_after_chat: p.illustration_after_chat.as_ref(),
            },
        )
        .await;
    }
}

#[allow(clippy::future_not_send)]
async fn run_chat_phase(p: RunChatPhaseParams<'_>) {
    let mcp_client_enabled = p.mcp_client.is_some();
    let use_mcp_tools = mcp_client_enabled
        && chat_tools_skip_reason(
            mcp_client_enabled,
            p.provider_enum.as_str(),
            p.chat_model,
            p.precompute_config,
        )
        .is_none();
    if use_mcp_tools {
        let client = p.mcp_client.as_ref().expect("mcp client checked above");
        info!(
            step = "tools_session_start",
            request_plan = p.request_plan,
            symbol = ?p.context_symbol,
            exchange_id = ?p.context_exchange_id,
            "llm_workflow"
        );
        let api_provider = ApiToolProvider {
            exchange_feeds: p.exchange_feeds.clone(),
            inner: client.clone(),
        };
        let allow_compute_plan_levels = p.request_plan && !finance_plan_ready(p.messages);
        let chat_tools = ChatToolProvider {
            inner: api_provider,
            allow_compute_plan_levels,
            sentiment_hint: p.sentiment_hint.clone(),
        };
        info!(
            step = "chat_tools_config",
            allow_compute_plan_levels,
            finance_plan_ready = finance_plan_ready(p.messages),
            "llm_workflow"
        );
        run_tools_session(
            p.session,
            p.msg_stream,
            RunToolsParams {
                router: p.router,
                provider: p.provider_enum,
                messages: p.messages,
                chat_model: p.chat_model,
                finance_model: p.finance_model,
                tools_provider: &chat_tools,
                request_plan: p.request_plan,
                chat_input_tokens: p.chat_input_tokens,
                illustration_after_chat: p.illustration_after_chat.as_ref(),
            },
        )
        .await;
    } else {
        run_chat_without_tools_path(p).await;
    }
}

#[allow(clippy::future_not_send)]
async fn abort_llm_pipeline_after_phase_failure(
    session: &mut actix_ws::Session,
    phase: &'static str,
) {
    info!(
        step = "pipeline_abort",
        phase, "llm_workflow downstream phases skipped after upstream LLM failure"
    );
    finish_stream(session).await;
}

/// Parameters for vision, finance, and pattern steps before chat synthesis.
struct UpstreamPipelineParams<'a> {
    session: &'a mut actix_ws::Session,
    messages: &'a mut [open_trading_llm::LlmMessage],
    req: &'a LlmChatRequest,
    router: &'a open_trading_llm::LlmRouter,
    finance_provider_enum: open_trading_llm::LlmProvider,
    vision_provider_enum: open_trading_llm::LlmProvider,
    finance_model: &'a str,
    vision_model: &'a str,
    use_finance_layer: bool,
    exchange_feeds: LlmExchangeFeedState,
}

/// Runs vision, market precompute, finance, and pattern vision; `None` when a step fails.
#[allow(clippy::future_not_send)]
async fn run_upstream_pipeline_before_chat(
    p: UpstreamPipelineParams<'_>,
) -> Option<(
    VisionPipelineOutcome,
    Option<serde_json::Value>,
    bool,
    bool,
    Option<PatternIllustrationJob>,
)> {
    let vision_pipeline = prepare_screenshots_and_vision(
        p.session,
        p.messages,
        p.req,
        p.router,
        p.vision_provider_enum.clone(),
        p.vision_model,
        p.use_finance_layer,
    )
    .await;
    if vision_pipeline.generic_vision_failed {
        abort_llm_pipeline_after_phase_failure(p.session, "vision").await;
        return None;
    }
    let (precomputed_market, request_plan, request_pattern_reco) =
        build_market_and_plan_data(p.req, &p.exchange_feeds, p.messages, p.use_finance_layer).await;
    info!(
        step = "market_data",
        request_plan,
        request_pattern_reco,
        has_precomputed = precomputed_market.is_some(),
        "llm_workflow"
    );
    let (pipeline_ok, illustration_job) =
        run_finance_and_pattern_pipeline(FinanceAndPatternPipelineParams {
            session: p.session,
            messages: p.messages,
            req: p.req,
            router: p.router,
            finance_provider_enum: p.finance_provider_enum,
            vision_provider_enum: p.vision_provider_enum,
            finance_model: p.finance_model,
            use_finance_layer: p.use_finance_layer,
            vision_pipeline: &vision_pipeline,
            precomputed_market: precomputed_market.as_ref(),
            request_plan,
            request_pattern_reco,
            screenshot_images: vision_pipeline.screenshot_images.as_ref(),
        })
        .await;
    if !pipeline_ok {
        abort_llm_pipeline_after_phase_failure(p.session, "finance_or_pattern_vision").await;
        return None;
    }
    Some((
        vision_pipeline,
        precomputed_market,
        request_plan,
        request_pattern_reco,
        illustration_job,
    ))
}

fn llm_request_precompute_config(req: &LlmChatRequest) -> Option<&PrecomputeConfigDto> {
    req.context
        .as_ref()
        .and_then(|c| c.precompute_config.as_ref())
}

#[allow(clippy::future_not_send)]
async fn run_llm_chat_flow(
    session: &mut actix_ws::Session,
    msg_stream: AggregatedMessageStream,
    params: LlmChatFlowParams<'_>,
) {
    let LlmChatFlowParams {
        req,
        messages,
        router,
        provider,
        provider_enum,
        finance_provider_enum,
        vision_provider_enum,
        chat_model,
        finance_model,
        vision_model,
        mcp_client,
        exchange_feeds,
    } = params;
    let use_finance_layer = finance_llm_enabled() && mcp_client.is_some();
    let Some((
        _vision_pipeline,
        precomputed_market,
        request_plan,
        request_pattern_reco,
        illustration_job,
    )) = run_upstream_pipeline_before_chat(UpstreamPipelineParams {
        session,
        messages,
        req,
        router,
        finance_provider_enum,
        vision_provider_enum,
        finance_model,
        vision_model,
        use_finance_layer,
        exchange_feeds: exchange_feeds.clone(),
    })
    .await
    else {
        return;
    };

    append_compute_plan_levels_allowed_flag(messages, request_plan);

    prepare_user_message_for_chat_phase(messages, request_pattern_reco);

    info!(
        step = "chat_phase",
        provider = %provider,
        chat_model = %chat_model,
        finance_model = %finance_model,
        use_finance_layer,
        request_plan,
        request_pattern_reco,
        "llm_workflow"
    );

    let chat_estimate = estimate_chat_synthesis_input_tokens(
        chat_model,
        messages,
        &provider_enum,
        mcp_client.as_ref(),
        &exchange_feeds,
        request_plan,
        llm_request_precompute_config(req),
    )
    .await;

    write_chat_llm_logs(
        &provider_enum,
        chat_model,
        messages,
        precomputed_market.as_ref(),
        &chat_estimate,
    );

    emit_phase_status(
        session,
        "chat",
        chat_model,
        provider,
        Some(chat_estimate.total_tokens),
        None,
    )
    .await;

    run_chat_phase(RunChatPhaseParams {
        session,
        msg_stream,
        router,
        provider_enum,
        messages,
        chat_model,
        finance_model,
        mcp_client,
        exchange_feeds,
        request_plan,
        context_symbol: req.context.as_ref().and_then(|c| c.symbol.as_deref()),
        context_exchange_id: req.context.as_ref().and_then(|c| c.exchange_id),
        sentiment_hint: req.context.as_ref().and_then(|c| c.user_sentiment.clone()),
        chat_input_tokens: Some(chat_estimate.total_tokens),
        illustration_after_chat: illustration_job,
        precompute_config: llm_request_precompute_config(req),
    })
    .await;
}

#[cfg(test)]
mod conversation_persist_tests {
    use super::*;
    use crate::conversation_messages::ConversationMessageRow;

    #[test]
    fn conversation_window_already_has_user_message_when_last_row_matches() {
        let rows = vec![
            ConversationMessageRow {
                role: "assistant".to_string(),
                content: "Hi".to_string(),
            },
            ConversationMessageRow {
                role: "user".to_string(),
                content: "  do pattern reco  ".to_string(),
            },
        ];
        assert!(conversation_window_already_has_user_message(
            &rows,
            "do pattern reco"
        ));
    }

    #[test]
    fn conversation_window_needs_user_message_when_last_row_differs() {
        let rows = vec![ConversationMessageRow {
            role: "user".to_string(),
            content: "older prompt".to_string(),
        }];
        assert!(!conversation_window_already_has_user_message(
            &rows,
            "new prompt"
        ));
    }
}

#[cfg(test)]
mod pattern_parse_tests {
    use super::*;
    use crate::routes::handlers::llm::{
        PrecomputeBlockTogglesDto, PrecomputeCoreBlockTogglesDto, PrecomputeCurrentValueFlagsPart1,
        PrecomputeFeedBlockTogglesDto, PrecomputeIntervalConfigDto,
    };

    #[test]
    fn parse_pattern_candidates_from_fenced_json() {
        let raw = r#"Analysis text here.

```json
{"pattern_candidates":[{"id":"bull_flag","reason":"Sharp rally into channel"},{"id":"ascending_triangle","reason":"Flat resistance"}]}
```"#;
        let candidates = parse_pattern_candidates_from_finance_content(raw);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].id, "bull_flag");
        assert_eq!(candidates[1].id, "ascending_triangle");
    }

    #[test]
    fn parse_pattern_candidates_empty_when_missing() {
        let raw = "No candidates in this reply.";
        assert_eq!(parse_pattern_candidates_from_finance_content(raw).len(), 0);
    }

    #[test]
    fn format_finance_candidates_for_pattern_vision_block() {
        let candidates = vec![
            PatternCandidate {
                id: "double_top".to_string(),
                reason: "Two peaks at resistance".to_string(),
            },
            PatternCandidate {
                id: "head_and_shoulders".to_string(),
                reason: "Three-peak structure".to_string(),
            },
        ];
        let block = format_finance_candidates_for_pattern_vision(&candidates);
        assert!(block.contains("Finance pattern candidates"));
        assert!(block.contains("hypotheses"));
        assert!(block.contains("canonical catalog"));
        assert!(!block.contains("MUST be one of"));
        assert!(block.contains("double_top"));
        assert!(block.contains("head_and_shoulders"));
    }

    #[test]
    fn clamp_pattern_bar_indices_clamps_out_of_range() {
        let mut pattern = PatternPayload {
            id: "descending_triangle".to_string(),
            name: "Descending Triangle".to_string(),
            start_time: 70.0,
            end_time: 120.0,
            lines: vec![
                PatternLinePayload {
                    label: "upper_trendline".to_string(),
                    from_time: 70.0,
                    from_price: 60_500.0,
                    to_time: 120.0,
                    to_price: 59_500.0,
                },
                PatternLinePayload {
                    label: "lower_trendline".to_string(),
                    from_time: 70.0,
                    from_price: 58_800.0,
                    to_time: 120.0,
                    to_price: 58_800.0,
                },
            ],
            ..Default::default()
        };
        assert!(clamp_pattern_bar_indices(&mut pattern, 80, None));
        assert!((pattern.end_time - 79.0).abs() < f64::EPSILON);
        assert!((pattern.lines[0].to_time - 79.0).abs() < f64::EPSILON);
        assert!((pattern.start_time - 70.0).abs() < f64::EPSILON);
    }

    #[test]
    fn clamp_pattern_bar_indices_respects_last_candle_index() {
        let mut pattern = PatternPayload {
            id: "descending_triangle".to_string(),
            name: "Descending Triangle".to_string(),
            start_time: 70.0,
            end_time: 120.0,
            lines: vec![PatternLinePayload {
                label: "upper_trendline".to_string(),
                from_time: 70.0,
                from_price: 60_500.0,
                to_time: 120.0,
                to_price: 59_500.0,
            }],
            ..Default::default()
        };
        assert!(clamp_pattern_bar_indices(&mut pattern, 115, Some(99)));
        assert!((pattern.end_time - 99.0).abs() < f64::EPSILON);
        assert!((pattern.lines[0].to_time - 99.0).abs() < f64::EPSILON);
    }

    #[test]
    fn format_finance_candidates_empty_fallback() {
        let block = format_finance_candidates_for_pattern_vision(&[]);
        assert!(block.contains("No finance candidates"));
        assert!(block.contains("canonical catalog"));
    }

    #[test]
    fn parse_pattern_detection_from_fenced_json() {
        let raw = r#"```json
{"patterns":[{"id":"double_top","name":"Double Top","bias":"bearish","confidence":0.8,"targets":[100.0],"invalidation":110.0,"comment":"test"}]}
```"#;
        let result = parse_pattern_detection_from_content(raw)
            .detection
            .expect("parse");
        assert_eq!(result.patterns.len(), 1);
        assert_eq!(result.patterns[0].id, "double_top");
    }

    #[test]
    fn parse_pattern_detection_from_bare_json() {
        let raw = r#"{"patterns":[]}"#;
        let result = parse_pattern_detection_from_content(raw)
            .detection
            .expect("parse");
        assert_eq!(result.patterns.len(), 0);
    }

    #[test]
    fn parse_pattern_detection_lenient_string_targets() {
        let raw = r#"{"patterns":[{"id":"bull_flag","name":"Bull Flag","targets":["58000","57000"],"invalidation":"56000","confidence":"0.75"}]}"#;
        let result = parse_pattern_detection_from_content(raw)
            .detection
            .expect("parse");
        assert_eq!(result.patterns.len(), 1);
        assert_eq!(result.patterns[0].targets, vec![58000.0, 57000.0]);
        assert!((result.patterns[0].invalidation - 56000.0).abs() < f64::EPSILON);
    }

    #[test]
    fn parse_pattern_detection_reports_error_when_no_json() {
        let outcome = parse_pattern_detection_from_content("Here is my analysis only.");
        assert!(outcome.detection.is_none());
        assert!(outcome.error.is_some());
        let msg = format_pattern_vision_parse_user_message(outcome.error.as_ref().unwrap());
        assert!(msg.starts_with("Pattern recognition failed:"));
        assert!(msg.contains("no JSON object"));
    }

    #[test]
    fn format_pattern_block_when_empty() {
        let block = format_pattern_detection_for_context(
            &PatternDetectionResult::default(),
            true,
            None,
            None,
        );
        assert!(block.contains("Pattern vision could not produce geometry"));
    }

    #[test]
    fn format_pattern_block_when_parse_failed() {
        let block = format_pattern_detection_for_context(
            &PatternDetectionResult::default(),
            false,
            None,
            Some("strict JSON parse: missing field"),
        );
        assert!(block.contains("JSON parse error"));
        assert!(block.contains("missing field"));
    }

    #[test]
    fn format_pattern_block_when_vision_api_failed() {
        let block = format_pattern_detection_for_context(
            &PatternDetectionResult::default(),
            false,
            Some("Rate limit reached. Wait a moment or switch provider."),
            None,
        );
        assert!(block.contains("Pattern vision API error"));
        assert!(block.contains("Rate limit"));
    }

    #[test]
    fn split_screenshot_attachments_routes_by_chart_type() {
        use crate::routes::handlers::llm::ScreenshotImageEntryDto;

        let images = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let entries = vec![
            ScreenshotImageEntryDto {
                index: 0,
                label: "Price".to_string(),
                origin: "in view".to_string(),
                timeframe: None,
                symbol: None,
                exchange_id: None,
                chart_type: Some("price".to_string()),
            },
            ScreenshotImageEntryDto {
                index: 1,
                label: "Pattern reco".to_string(),
                origin: "in view".to_string(),
                timeframe: None,
                symbol: None,
                exchange_id: None,
                chart_type: Some("patternReco".to_string()),
            },
            ScreenshotImageEntryDto {
                index: 2,
                label: "RSI".to_string(),
                origin: "from data".to_string(),
                timeframe: None,
                symbol: None,
                exchange_id: None,
                chart_type: Some("rsi".to_string()),
            },
        ];
        let split = split_screenshot_attachments(&images, Some(&entries));
        assert_eq!(split.pattern_images, vec!["b".to_string()]);
        assert_eq!(split.pattern_entries.len(), 1);
        assert_eq!(split.generic_images, vec!["a".to_string(), "c".to_string()]);
        assert_eq!(split.generic_entries.len(), 2);
    }

    #[test]
    fn split_screenshot_attachments_treats_missing_entry_as_generic() {
        let images = vec!["only".to_string()];
        let split = split_screenshot_attachments(&images, None);
        assert_eq!(split.pattern_images, Vec::<String>::new());
        assert_eq!(split.generic_images, vec!["only".to_string()]);
    }

    #[test]
    fn resolve_pattern_vision_images_falls_back_to_last_screenshot() {
        let tagged: Vec<String> = Vec::new();
        let all = vec!["generic".to_string(), "pattern_capture".to_string()];
        let resolved = resolve_pattern_vision_images(true, &tagged, &all);
        assert_eq!(resolved, vec!["pattern_capture".to_string()]);
    }

    #[test]
    fn resolve_pattern_vision_images_prefers_tagged_pattern_images() {
        let tagged = vec!["tagged".to_string()];
        let all = vec!["generic".to_string(), "tagged".to_string()];
        let resolved = resolve_pattern_vision_images(true, &tagged, &all);
        assert_eq!(resolved, tagged);
    }

    #[test]
    fn format_no_response_message_includes_model_and_detail() {
        let msg =
            format_no_response_message("ollama", "qwen3.5:9b", Some("context length exceeded"));
        assert!(msg.contains("qwen3.5:9b"));
        assert!(msg.contains("context length exceeded"));
        assert!(msg.contains("ollama"));
    }

    #[test]
    fn format_no_response_message_cloud_provider_hint() {
        let msg = format_no_response_message("openrouter", "openai/gpt-4o-mini", None);
        assert!(msg.contains("openrouter"));
        assert!(msg.contains("openai/gpt-4o-mini"));
        assert!(msg.contains("API key"));
        assert!(!msg.contains("Ollama"));
    }

    #[test]
    fn status_frame_includes_provider() {
        let json = send_phase_status("finance", "gpt-4o-mini", "openrouter", Some(100), None);
        assert!(json.contains("\"provider\":\"openrouter\""));
    }

    #[test]
    fn resolve_pattern_vision_model_maps_qwen3_vl_thinking_to_instruct() {
        use crate::routes::handlers::llm::resolve_pattern_vision_model;

        assert_eq!(
            resolve_pattern_vision_model("ollama", "qwen3-vl:8b",),
            "qwen3-vl:8b-instruct"
        );
    }

    #[test]
    fn user_message_already_has_precomputed_json_detects_marker() {
        assert!(!user_message_already_has_precomputed_json("hello"));
        assert!(user_message_already_has_precomputed_json(&format!(
            "question\n\n{PRECOMPUTED_JSON_IN_USER_MSG_MARKER}. more text"
        )));
    }

    #[test]
    fn finance_plan_ready_detects_plan_in_finance_block() {
        let finance = r#"Bearish bias.

```json
{"direction":"SHORT","entry":"60000","targets":["59000"],"invalidation":"61000","timing":"2-4 days"}
```"#;
        let content = format!("user question\n\n---\n{FINANCE_BLOCK_HEADER}\n{finance}");
        let messages = vec![open_trading_llm::LlmMessage::user(content)];
        assert!(finance_plan_ready(&messages));
    }

    #[test]
    fn finance_plan_ready_detects_multiline_plan_json() {
        let finance = r#"Analysis line.

Plan:
{
  "direction": "SHORT",
  "entry": "Near $63,500",
  "targets": ["$61,000"],
  "invalidation": "Close above $64,500",
  "timing": "3-7 days"
}"#;
        let content = format!("user question\n\n---\n{FINANCE_BLOCK_HEADER}\n{finance}");
        let messages = vec![open_trading_llm::LlmMessage::user(content)];
        assert!(finance_plan_ready(&messages));
    }

    #[test]
    fn parse_plan_from_multiline_bare_json_block() {
        let finance = r#"Analysis line.

Plan:
{
  "direction": "SHORT",
  "entry": "Near $63,500 - $64,000",
  "targets": [
    "$61,000",
    "$59,000",
    "$57,000"
  ],
  "invalidation": "Close above $64,500",
  "timing": "Targets expected within 3–10 days based on 4h momentum shifts and volatility"
}"#;
        let plan = parse_plan_from_content(finance).expect("multiline bare plan");
        assert_eq!(plan.direction, "SHORT");
        assert_eq!(plan.targets.len(), 3);
    }

    #[test]
    fn parse_plan_skips_unrelated_json_objects() {
        let content = r#"Noise {"meta":{"symbol":"BTCUSDT"}} then plan:
{
  "direction": "LONG",
  "entry": "100",
  "targets": ["110"],
  "invalidation": "90",
  "timing": "1 week"
}"#;
        let plan = parse_plan_from_content(content).expect("plan after unrelated json");
        assert_eq!(plan.direction, "LONG");
    }

    #[test]
    fn resolve_plan_falls_back_to_finance_block() {
        let finance = r#"Bearish.

```json
{"direction":"SHORT","entry":"60000","targets":["59000"],"invalidation":"61000","timing":"2-4 days"}
```"#;
        let content = format!("q\n\n---\n{FINANCE_BLOCK_HEADER}\n{finance}");
        let messages = vec![open_trading_llm::LlmMessage::user(content)];
        let plan = resolve_plan_from_messages(&messages, "Digest only, no JSON here.")
            .expect("plan from finance");
        assert_eq!(plan.direction, "SHORT");
    }

    #[test]
    fn normalize_compute_plan_levels_args_null_context_becomes_empty() {
        let raw = r#"{"symbol":"BTCUSDT","timeframe":"4h","exchange_id":1,"context_summary":null}"#;
        let out = normalize_compute_plan_levels_args(raw, Some("bearish")).expect("normalize");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["context_summary"], "");
        assert_eq!(v["sentiment_hint"], "bearish");
    }

    #[test]
    fn strip_precomputed_json_removes_marker_and_json() {
        let question = "Can you find a pattern on BTC?";
        let pre = serde_json::json!({"meta":{"symbol":"BTCUSDT"},"performance":[]});
        let compact = serde_json::to_string(&pre).unwrap();
        let intro = precomputed_json_intro(&pre);
        let content = format!("{question}{intro}{compact}");
        let stripped = strip_precomputed_json_from_content(&content);
        assert_eq!(stripped, question);
        assert!(!stripped.contains(PRECOMPUTED_JSON_IN_USER_MSG_MARKER));
    }

    #[test]
    fn strip_precomputed_json_preserves_section_separator_before_finance() {
        let question = "Find a pattern and draw it";
        let pre = serde_json::json!({"meta":{"symbol":"BTCUSDT"}});
        let compact = serde_json::to_string(&pre).unwrap();
        let intro = precomputed_json_intro(&pre);
        let content =
            format!("{question}{intro}{compact}\n\n---\n{FINANCE_BLOCK_HEADER}\nFinance body.");
        let stripped = strip_precomputed_json_from_content(&content);
        assert!(!stripped.contains("draw it---"));
        assert!(stripped.contains(&format!("---\n{FINANCE_BLOCK_HEADER}")));
        assert!(stripped.contains("Finance body."));
    }

    #[test]
    fn strip_pattern_candidates_json_removes_fenced_block_and_preamble() {
        let raw = r#"Essay intro.

Pattern Candidate Suggestions
1. Ascending triangle.

Outputting JSON for downstream pattern-recognition tools:

```json
{"pattern_candidates":[{"id":"ascending_triangle","reason":"Higher lows"}]}
```

---
Pattern recognition (authoritative for this turn):
1. Ascending Triangle (ascending_triangle)
"#;
        let stripped = strip_pattern_candidates_json_from_content(raw);
        assert!(stripped.contains("Essay intro."));
        assert!(stripped.contains("Pattern Candidate Suggestions"));
        assert!(stripped.contains("Pattern recognition (authoritative"));
        assert!(!stripped.contains("pattern_candidates"));
        assert!(!stripped.contains(PATTERN_CANDIDATES_JSON_PREAMBLE));
    }

    #[test]
    fn prepare_user_message_for_chat_phase_strips_precomputed_and_candidates() {
        let question = "User question";
        let pre = serde_json::json!({"meta":{"symbol":"BTCUSDT"}});
        let compact = serde_json::to_string(&pre).unwrap();
        let intro = precomputed_json_intro(&pre);
        let finance = r#"Finance analysis text.

Outputting JSON for downstream pattern-recognition tools:

```json
{"pattern_candidates":[{"id":"bull_flag","reason":"Momentum"}]}
```"#;
        let pattern_block = "\n\n---\nPattern recognition (authoritative for this turn):\n1. Bull Flag (bull_flag)\n";
        let content = format!(
            "{question}{intro}{compact}\n\n---\n{FINANCE_BLOCK_HEADER}\n{finance}{pattern_block}"
        );
        let mut messages = vec![open_trading_llm::LlmMessage::user(content)];
        prepare_user_message_for_chat_phase(&mut messages, true);
        let user = &messages[0].content;
        assert!(user.starts_with(question));
        assert!(!user.contains(PRECOMPUTED_JSON_IN_USER_MSG_MARKER));
        assert!(!user.contains("pattern_candidates"));
        assert!(user.contains("Finance analysis text."));
        assert!(user.contains("Pattern recognition (authoritative"));
    }

    #[test]
    fn precomputed_json_intro_mentions_current_value() {
        let pre = serde_json::json!({
            "ohlc": { "1d": [{ "close": 63300.0 }], "current_value": { "close": 63200.0 } }
        });
        let intro = precomputed_json_intro(&pre);
        assert!(intro.contains("current_value"));
        assert!(intro.contains("ohlc"));
    }

    #[test]
    fn map_timeframe_to_interval_accepts_api_interval_labels() {
        assert_eq!(map_timeframe_to_interval("4h"), Some("4h"));
        assert_eq!(map_timeframe_to_interval("240"), Some("4h"));
        assert_eq!(map_timeframe_to_interval("1d"), Some("1d"));
        assert_eq!(map_timeframe_to_interval("1D"), Some("1d"));
    }

    #[test]
    fn truncate_macd_to_current_keeps_last_point_only() {
        let series = serde_json::json!([
            { "index": 0, "macd": 1.0, "signal": 0.5, "hist": 0.5 },
            { "index": 1, "macd": 2.0, "signal": 1.0, "hist": 1.0 }
        ]);
        let current = truncate_macd_to_current(&series).expect("macd");
        assert_eq!(
            current.get("macd").and_then(serde_json::Value::as_f64),
            Some(2.0)
        );
        assert!(current.get("index").is_none());
    }

    #[test]
    fn filter_indicator_block_chip_is_full_history() {
        let block = serde_json::json!({
            "mfi": [
                { "index": 0, "mfi": 40.0 },
                { "index": 1, "mfi": 55.0 }
            ]
        });
        let config = PrecomputeConfigDto {
            intervals: PrecomputeIntervalConfigDto {
                mfi: vec!["4h".to_string()],
                ..PrecomputeIntervalConfigDto::default()
            },
            ..PrecomputeConfigDto::default()
        };
        let out = filter_indicator_block_by_config(&block, "4h", &config).expect("block");
        let mfi = out.get("mfi").expect("mfi");
        assert!(mfi.is_array());
        assert_eq!(mfi.as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn format_current_value_indicator_block_is_latest_only() {
        let block = serde_json::json!({
            "macd": [
                { "index": 0, "macd": 1.0, "signal": 0.5, "hist": 0.5 },
                { "index": 1, "macd": 2.0, "signal": 1.0, "hist": 1.0 }
            ]
        });
        let config = PrecomputeConfigDto {
            intervals: PrecomputeIntervalConfigDto {
                current_value_part1: PrecomputeCurrentValueFlagsPart1 {
                    macd: true,
                    ..PrecomputeCurrentValueFlagsPart1::default()
                },
                ..PrecomputeIntervalConfigDto::default()
            },
            ..PrecomputeConfigDto::default()
        };
        let out = format_current_value_indicator_block(&block, &config).expect("block");
        let macd = out.get("macd").expect("macd");
        assert_eq!(
            macd.get("macd").and_then(serde_json::Value::as_f64),
            Some(2.0)
        );
    }

    #[test]
    fn precomputed_meta_includes_market_type() {
        let meta = precomputed_meta_object("BTCUSD", "1d", 10, "perpetual");
        assert_eq!(
            meta.get("market_type").and_then(serde_json::Value::as_str),
            Some("perpetual")
        );
        assert_eq!(
            meta.get("symbol").and_then(serde_json::Value::as_str),
            Some("BTCUSD")
        );
    }

    #[test]
    fn effective_candle_intervals_uses_chips_only() {
        let config = PrecomputeConfigDto {
            intervals: PrecomputeIntervalConfigDto {
                candles: vec!["1d".to_string()],
                current_value_part1: PrecomputeCurrentValueFlagsPart1 {
                    candles: true,
                    macd: true,
                    ..PrecomputeCurrentValueFlagsPart1::default()
                },
                ..PrecomputeIntervalConfigDto::default()
            },
            ..PrecomputeConfigDto::default()
        };
        let intervals = effective_candle_intervals(Some(&config));
        assert!(intervals.contains(&"1d"));
        assert!(!intervals.contains(&"4h"));
    }

    #[test]
    fn precompute_supersedes_false_for_default_config() {
        let config = PrecomputeConfigDto {
            blocks: PrecomputeBlockTogglesDto {
                core: PrecomputeCoreBlockTogglesDto {
                    include_performance_panel: true,
                    ..PrecomputeCoreBlockTogglesDto::default()
                },
                ..PrecomputeBlockTogglesDto::default()
            },
            ..PrecomputeConfigDto::default()
        };
        assert!(!precompute_supersedes_chat_tools(Some(&config)));
    }

    #[test]
    fn precompute_supersedes_true_with_candle_interval_chips() {
        let config = PrecomputeConfigDto {
            intervals: PrecomputeIntervalConfigDto {
                candles: vec!["1h".to_string(), "4h".to_string()],
                ..PrecomputeIntervalConfigDto::default()
            },
            ..PrecomputeConfigDto::default()
        };
        assert!(precompute_supersedes_chat_tools(Some(&config)));
    }

    #[test]
    fn precompute_supersedes_true_with_interval_chips_without_feed_snapshot() {
        let config = PrecomputeConfigDto {
            intervals: PrecomputeIntervalConfigDto {
                candles: vec!["1h".to_string()],
                ..PrecomputeIntervalConfigDto::default()
            },
            blocks: PrecomputeBlockTogglesDto {
                feed: PrecomputeFeedBlockTogglesDto {
                    include_feed_snapshot: false,
                    ..PrecomputeFeedBlockTogglesDto::default()
                },
                ..PrecomputeBlockTogglesDto::default()
            },
        };
        assert!(precompute_supersedes_chat_tools(Some(&config)));
    }

    #[test]
    fn precompute_supersedes_false_for_performance_and_trends_only() {
        let config = PrecomputeConfigDto {
            blocks: PrecomputeBlockTogglesDto {
                core: PrecomputeCoreBlockTogglesDto {
                    include_performance_panel: true,
                    include_trends: true,
                },
                ..PrecomputeBlockTogglesDto::default()
            },
            ..PrecomputeConfigDto::default()
        };
        assert!(!precompute_supersedes_chat_tools(Some(&config)));
    }
}

#[allow(clippy::future_not_send)]
#[get("/llm/chat/stream")]
pub async fn llm_chat_stream(
    state: Data<crate::server::AppState>,
    req: HttpRequest,
    body: Payload,
) -> ActixResult<impl actix_web::Responder> {
    let session_user_id = match crate::session_auth::user_id_from_request(&req) {
        Ok(id) => id,
        Err(e) => return Ok(e.error_response()),
    };
    info!("LLM chat stream WebSocket handshake");
    let mcp_client = state.mcp_client.clone();
    let db = state.db.clone();
    let (response, session, msg_stream) = actix_ws::handle(&req, body)?;
    let msg_stream = msg_stream
        .max_frame_size(LLM_WS_MAX_FRAME_SIZE)
        .aggregate_continuations()
        .max_continuation_size(LLM_WS_MAX_FRAME_SIZE);
    actix_web::rt::spawn(run_llm_stream_session(
        session,
        msg_stream,
        LlmExchangeFeedState {
            ticker_state: state.ticker_state.clone(),
            order_book_state: state.order_book_state.clone(),
            order_book_registry: state.order_book_subscription_registry.clone(),
        },
        mcp_client,
        db,
        session_user_id,
    ));
    Ok(response)
}
