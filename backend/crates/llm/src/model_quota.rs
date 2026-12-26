// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! One-line quota / context summaries for model list tooltips.

use crate::{LlmModelEntry, ModelBilling};

fn format_token_count(n: u32) -> String {
    if n >= 1_000_000 && n.is_multiple_of(1_000_000) {
        format!("{}M", n / 1_000_000)
    } else if n >= 1_000 && n.is_multiple_of(1_000) {
        format!("{}k", n / 1_000)
    } else {
        n.to_string()
    }
}

fn format_billing_summary(billing: ModelBilling) -> String {
    match billing {
        ModelBilling::Free => "Billing: free".to_string(),
        ModelBilling::Paid => "Billing: paid".to_string(),
    }
}

fn format_token_only_summary(max_in: Option<u32>, max_out: Option<u32>) -> Option<String> {
    match (max_in, max_out) {
        (Some(i), Some(o)) => Some(format!(
            "Context: {} in / {} out tokens",
            format_token_count(i),
            format_token_count(o)
        )),
        (Some(i), None) => Some(format!("Context: {} in tokens", format_token_count(i))),
        (None, Some(o)) => Some(format!("Context: {} out tokens", format_token_count(o))),
        (None, None) => None,
    }
}

/// Returns a one-line quota summary for model list tooltips when metadata is available.
#[must_use]
pub fn quota_summary_for_model(_provider_id: &str, entry: &LlmModelEntry) -> Option<String> {
    if let Some(billing) = entry.billing {
        return Some(format_billing_summary(billing));
    }
    format_token_only_summary(entry.max_input_tokens, entry.max_output_tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_summary_uses_billing() {
        let entry = LlmModelEntry {
            id: "x".into(),
            label: "X".into(),
            capabilities: None,
            max_input_tokens: None,
            max_output_tokens: None,
            billing: Some(ModelBilling::Free),
            rate_limit_tier: None,
        };
        assert_eq!(
            quota_summary_for_model("openrouter", &entry).as_deref(),
            Some("Billing: free")
        );
    }

    #[test]
    fn quota_summary_falls_back_to_context_tokens() {
        let entry = LlmModelEntry {
            id: "openai/gpt-oss-120b".into(),
            label: "GPT OSS 120B".into(),
            capabilities: None,
            max_input_tokens: Some(128_000),
            max_output_tokens: Some(16_384),
            billing: None,
            rate_limit_tier: Some("High".into()),
        };
        assert_eq!(
            quota_summary_for_model("groq", &entry).as_deref(),
            Some("Context: 128k in / 16384 out tokens")
        );
    }
}
