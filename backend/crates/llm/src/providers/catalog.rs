// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! Static provider catalog: ids, URLs, and capabilities.

/// Wire protocol kind for a provider entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    Ollama,
    Anthropic,
    OpenAiCompatible,
    Gemini,
}

/// Chat/stream/vision modes for a provider.
#[derive(Debug, Clone, Copy)]
pub struct ProviderModes {
    pub chat: bool,
    pub stream: bool,
    pub vision: bool,
}

/// Static capabilities advertised for a provider.
#[derive(Debug, Clone, Copy)]
pub struct ProviderCapabilities {
    pub modes: ProviderModes,
    pub tools: bool,
}

/// Catalog entry for one LLM host.
#[derive(Debug, Clone)]
pub struct ProviderSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub group: &'static str,
    pub kind: ProviderKind,
    pub default_base_url: &'static str,
    pub env_api_key: &'static str,
    pub capabilities: ProviderCapabilities,
}

const CAP_CHAT: ProviderCapabilities = ProviderCapabilities {
    modes: ProviderModes {
        chat: true,
        stream: true,
        vision: false,
    },
    tools: true,
};

const CAP_CHAT_VISION: ProviderCapabilities = ProviderCapabilities {
    modes: ProviderModes {
        chat: true,
        stream: true,
        vision: true,
    },
    tools: true,
};

/// Default Ollama HTTP base URL when none is configured.
pub const DEFAULT_OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";

/// All known providers in display order.
pub const PROVIDER_CATALOG: &[ProviderSpec] = &[
    ProviderSpec {
        id: "ollama",
        display_name: "Ollama",
        group: "local",
        kind: ProviderKind::Ollama,
        default_base_url: DEFAULT_OLLAMA_BASE_URL,
        env_api_key: "",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "groq",
        display_name: "Groq",
        group: "free",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.groq.com/openai/v1",
        env_api_key: "GROQ_API_KEY",
        capabilities: CAP_CHAT,
    },
    ProviderSpec {
        id: "openrouter",
        display_name: "OpenRouter",
        group: "free",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://openrouter.ai/api/v1",
        env_api_key: "OPENROUTER_API_KEY",
        capabilities: CAP_CHAT,
    },
    ProviderSpec {
        id: "gemini",
        display_name: "Google Gemini",
        group: "free",
        kind: ProviderKind::Gemini,
        default_base_url: "https://generativelanguage.googleapis.com/v1beta",
        env_api_key: "GEMINI_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "cerebras",
        display_name: "Cerebras",
        group: "free",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.cerebras.ai/v1",
        env_api_key: "CEREBRAS_API_KEY",
        capabilities: CAP_CHAT,
    },
    ProviderSpec {
        id: "huggingface",
        display_name: "HuggingFace",
        group: "free",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://router.huggingface.co/v1",
        env_api_key: "HUGGINGFACE_API_KEY",
        capabilities: CAP_CHAT,
    },
    ProviderSpec {
        id: "zai",
        display_name: "Z.ai (Free)",
        group: "free",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.z.ai/api/paas/v4",
        env_api_key: "ZAI_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "openai",
        display_name: "OpenAI",
        group: "paid",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.openai.com/v1",
        env_api_key: "OPENAI_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "anthropic",
        display_name: "Anthropic",
        group: "paid",
        kind: ProviderKind::Anthropic,
        default_base_url: "https://api.anthropic.com",
        env_api_key: "ANTHROPIC_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "mistral",
        display_name: "Mistral AI (Experiment)",
        group: "free",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.mistral.ai/v1",
        env_api_key: "MISTRAL_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "mistral-scale",
        display_name: "Mistral AI (Scale)",
        group: "paid",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.mistral.ai/v1",
        env_api_key: "MISTRAL_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "cohere",
        display_name: "Cohere",
        group: "paid",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.cohere.com/compatibility/v1",
        env_api_key: "COHERE_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "xai",
        display_name: "xAI",
        group: "paid",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.x.ai/v1",
        env_api_key: "XAI_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "moonshot",
        display_name: "Moonshot AI (Kimi)",
        group: "paid",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.moonshot.ai/v1",
        env_api_key: "MOONSHOT_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "zai-pro",
        display_name: "Z.ai (Pro)",
        group: "paid",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "https://api.z.ai/api/paas/v4",
        env_api_key: "ZAI_API_KEY",
        capabilities: CAP_CHAT_VISION,
    },
    ProviderSpec {
        id: "custom",
        display_name: "Custom endpoint",
        group: "custom",
        kind: ProviderKind::OpenAiCompatible,
        default_base_url: "",
        env_api_key: "",
        capabilities: CAP_CHAT,
    },
];

/// Returns the catalog entry for `id`, if known.
#[must_use]
pub fn get_provider_spec(id: &str) -> Option<&'static ProviderSpec> {
    let lower = id.to_lowercase();
    PROVIDER_CATALOG.iter().find(|p| p.id == lower)
}

/// Returns true when `id` matches a catalog provider.
#[must_use]
pub fn is_known_provider_id(id: &str) -> bool {
    get_provider_spec(id).is_some()
}

/// Lowercases and trims a provider id string (does not remap unknown ids).
#[must_use]
pub fn normalize_provider_id(id: &str) -> String {
    id.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_known_provider() {
        assert_eq!(normalize_provider_id("Groq"), "groq");
        assert_eq!(normalize_provider_id("unknown"), "unknown");
    }

    #[test]
    fn is_known_provider_id_rejects_unknown() {
        assert!(is_known_provider_id("openrouter"));
        assert!(!is_known_provider_id("unknown"));
    }

    #[test]
    fn catalog_lists_all_providers() {
        assert_eq!(PROVIDER_CATALOG.len(), 16);
        assert!(!is_known_provider_id("github"));
        let ids: Vec<_> = PROVIDER_CATALOG.iter().map(|p| p.id).collect();
        assert_eq!(ids[ids.len() - 1], "custom");
        assert_eq!(ids[ids.len() - 2], "zai-pro");
    }
}
