// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! Loads `backend/.env` (or packaged `backend.env`) for sidecar processes.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const SIDECAR_ENV_KEYS: &[&str] = &["MCP_ENABLED", "FINANCE_LLM_ENABLED", "MCP_CORS_ENABLED"];

const FEEDBACK_ENV_KEYS: &[&str] = &["SLACK_BOT_TOKEN", "SLACK_OPENTRADING_CHANNEL_ID"];

const LLM_PROVIDER_ENV_KEYS: &[&str] = &[
    "LLM_DEMO_KEYS_ENABLED",
    "GROQ_API_KEY",
    "OPENROUTER_API_KEY",
    "GEMINI_API_KEY",
    "CEREBRAS_API_KEY",
    "HUGGINGFACE_API_KEY",
    "ZAI_API_KEY",
    "MISTRAL_API_KEY",
    "COHERE_API_KEY",
    "XAI_API_KEY",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "OLLAMA_BASE_URL",
    "OLLAMA_MODEL",
    "OLLAMA_NUM_CTX",
    "OLLAMA_REQUEST_TIMEOUT_SECS",
    "PATTERN_VISION_OLLAMA_MODEL",
];

/// Parsed backend env file plus the path it was loaded from.
pub struct BackendEnv {
    pub vars: HashMap<String, String>,
    pub path: Option<PathBuf>,
}

/// Parses KEY=VALUE lines from a dotenv file (no variable expansion).
pub fn parse_env_file(content: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(eq) = trimmed.find('=') else {
            continue;
        };
        if eq == 0 {
            continue;
        }
        let key = trimmed[..eq].trim();
        if key.is_empty() {
            continue;
        }
        let mut value = trimmed[eq + 1..].trim().to_string();
        if (value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\''))
        {
            value = value[1..value.len() - 1].to_string();
        }
        out.insert(key.to_string(), value);
    }
    out
}

fn resolve_backend_env_path(hint: &Path) -> Option<PathBuf> {
    if hint.is_file() {
        return Some(hint.to_path_buf());
    }
    None
}

/// Loads backend env from `backend/.env` (dev) or packaged `backend.env`.
pub fn load_backend_env(env_path_hint: &Path) -> BackendEnv {
    let Some(env_path) = resolve_backend_env_path(env_path_hint) else {
        return BackendEnv {
            vars: HashMap::new(),
            path: None,
        };
    };
    match fs::read_to_string(&env_path) {
        Ok(content) => BackendEnv {
            vars: parse_env_file(&content),
            path: Some(env_path),
        },
        Err(err) => {
            eprintln!("[env] Failed to read {}: {err}", env_path.display());
            BackendEnv {
                vars: HashMap::new(),
                path: Some(env_path),
            }
        }
    }
}

fn pick_keys(vars: &HashMap<String, String>, keys: &[&str]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for key in keys {
        if let Some(value) = vars.get(*key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                out.insert((*key).to_string(), trimmed.to_string());
            }
        }
    }
    out
}

/// Sidecar flag vars from backend env.
pub fn pick_sidecar_env_vars(vars: &HashMap<String, String>) -> HashMap<String, String> {
    pick_keys(vars, SIDECAR_ENV_KEYS)
}

/// Slack feedback vars from backend env.
pub fn pick_feedback_env_vars(vars: &HashMap<String, String>) -> HashMap<String, String> {
    pick_keys(vars, FEEDBACK_ENV_KEYS)
}

/// LLM provider vars from backend env.
pub fn pick_llm_env_vars(vars: &HashMap<String, String>) -> HashMap<String, String> {
    pick_keys(vars, LLM_PROVIDER_ENV_KEYS)
}

/// Configured LLM env key names (for logging).
pub fn configured_llm_env_keys(vars: &HashMap<String, String>) -> Vec<String> {
    LLM_PROVIDER_ENV_KEYS
        .iter()
        .filter(|key| {
            vars.get(**key)
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
        })
        .map(|k| (*k).to_string())
        .collect()
}

/// Configured feedback env key names (for logging).
pub fn configured_feedback_env_keys(vars: &HashMap<String, String>) -> Vec<String> {
    FEEDBACK_ENV_KEYS
        .iter()
        .filter(|key| {
            vars.get(**key)
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
        })
        .map(|k| (*k).to_string())
        .collect()
}
