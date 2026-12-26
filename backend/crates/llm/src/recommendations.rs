// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! Embedded UI model recommendations per provider and pipeline role.

use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const RECOMMENDATIONS_JSON: &str = include_str!("../llm-model-recommendations.json");

/// Pipeline role for model recommendation lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LlmModelRole {
    Finance,
    Chat,
    Vision,
}

/// Per-role recommendation flags returned with model list entries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelRecommendationFlags {
    pub finance: bool,
    pub chat: bool,
    pub vision: bool,
}

#[derive(Debug, Deserialize)]
struct RecommendationsFile {
    providers: HashMap<String, ProviderRoleLists>,
}

#[derive(Debug, Deserialize)]
struct ProviderRoleLists {
    #[serde(default)]
    finance: Vec<String>,
    #[serde(default)]
    chat: Vec<String>,
    #[serde(default)]
    vision: Vec<String>,
}

#[derive(Debug)]
struct ProviderRecommendationSets {
    finance: HashSet<String>,
    chat: HashSet<String>,
    vision: HashSet<String>,
}

static RECOMMENDATIONS: LazyLock<HashMap<String, ProviderRecommendationSets>> =
    LazyLock::new(load_recommendations);

fn load_recommendations() -> HashMap<String, ProviderRecommendationSets> {
    let parsed: RecommendationsFile = serde_json::from_str(RECOMMENDATIONS_JSON)
        .unwrap_or_else(|e| panic!("invalid llm-model-recommendations.json: {e}"));
    parsed
        .providers
        .into_iter()
        .map(|(provider, lists)| {
            (
                provider,
                ProviderRecommendationSets {
                    finance: lists.finance.into_iter().collect(),
                    chat: lists.chat.into_iter().collect(),
                    vision: lists.vision.into_iter().collect(),
                },
            )
        })
        .collect()
}

const fn role_set(sets: &ProviderRecommendationSets, role: LlmModelRole) -> &HashSet<String> {
    match role {
        LlmModelRole::Finance => &sets.finance,
        LlmModelRole::Chat => &sets.chat,
        LlmModelRole::Vision => &sets.vision,
    }
}

/// Returns true when `model_id` is recommended for `provider` and `role`.
#[must_use]
pub fn is_recommended(provider: &str, role: LlmModelRole, model_id: &str) -> bool {
    let Some(sets) = RECOMMENDATIONS.get(provider) else {
        return false;
    };
    role_set(sets, role).contains(model_id)
}

/// Builds per-role recommendation flags for a model id under `provider`.
#[must_use]
pub fn recommendation_flags(provider: &str, model_id: &str) -> ModelRecommendationFlags {
    ModelRecommendationFlags {
        finance: is_recommended(provider, LlmModelRole::Finance, model_id),
        chat: is_recommended(provider, LlmModelRole::Chat, model_id),
        vision: is_recommended(provider, LlmModelRole::Vision, model_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groq_vision_recommendations() {
        assert!(is_recommended(
            "groq",
            LlmModelRole::Vision,
            "qwen/qwen3.8-27b"
        ));
        let flags = recommendation_flags("groq", "openai/gpt-oss-120b");
        assert!(flags.finance);
        assert!(!flags.vision);
        assert!(!is_recommended(
            "groq",
            LlmModelRole::Vision,
            "openai/gpt-oss-120b"
        ));
    }

    #[test]
    fn unknown_provider_returns_false_flags() {
        let flags = recommendation_flags("unknown", "any-model");
        assert_eq!(flags, ModelRecommendationFlags::default());
    }
}
