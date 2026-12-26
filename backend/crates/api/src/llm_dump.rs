// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! CLI: dumps live LLM model catalogs for free providers + Ollama to JSON.

use chrono::Utc;
use open_trading_llm::{
    DEFAULT_OLLAMA_BASE_URL, LlmModelEntry, RouterCredentials, build_router,
    list_public_openrouter_models,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::PathBuf;
use tracing::warn;

const DEFAULT_OUTPUT: &str = "crates/llm/llm-models-catalog.json";

const DUMP_PROVIDERS: &[&str] = &[
    "groq",
    "openrouter",
    "gemini",
    "cerebras",
    "huggingface",
    "zai",
    "zai-pro",
    "mistral",
    "ollama",
    "cohere",
    "xai",
    "moonshot",
];

#[derive(Serialize)]
struct ProviderDump {
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    models: Vec<LlmModelEntry>,
}

#[derive(Serialize)]
struct CatalogDump {
    fetched_at: String,
    providers: BTreeMap<String, ProviderDump>,
}

struct DumpOptions {
    stdout: bool,
    output_path: PathBuf,
}

fn router_credentials_from_env() -> RouterCredentials {
    let ollama_base_url = std::env::var("OLLAMA_BASE_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_OLLAMA_BASE_URL.to_string());
    RouterCredentials {
        ollama_base_url,
        openai_api_key: None,
        anthropic_api_key: None,
        provider_keys: HashMap::default(),
        custom_base_url: None,
        custom_api_key: None,
    }
}

fn parse_options(args: &[String]) -> Result<DumpOptions, String> {
    let mut stdout = false;
    let mut output_path = PathBuf::from(DEFAULT_OUTPUT);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--stdout" => stdout = true,
            "-o" | "--output" => {
                let path = args
                    .get(i + 1)
                    .ok_or_else(|| "missing value for --output".to_string())?;
                output_path = PathBuf::from(path);
                i += 1;
            }
            flag => return Err(format!("unknown argument: {flag}")),
        }
        i += 1;
    }
    Ok(DumpOptions {
        stdout,
        output_path,
    })
}

async fn fetch_provider_models(
    router: &open_trading_llm::LlmRouter,
    provider_id: &str,
) -> ProviderDump {
    if provider_id == "openrouter" && router.client("openrouter").is_none() {
        return match list_public_openrouter_models().await {
            Ok(models) => ProviderDump {
                source: "api".to_string(),
                error: None,
                models,
            },
            Err(e) => ProviderDump {
                source: "error".to_string(),
                error: Some(e.user_message()),
                models: Vec::new(),
            },
        };
    }

    let Some(client) = router.client(provider_id) else {
        return ProviderDump {
            source: "error".to_string(),
            error: Some(format!(
                "Provider {provider_id} is not configured. Add an API key in backend/.env or enable LLM_DEMO_KEYS_ENABLED."
            )),
            models: Vec::new(),
        };
    };

    match client.list_models().await {
        Ok(models) => ProviderDump {
            source: "api".to_string(),
            error: None,
            models,
        },
        Err(e) => ProviderDump {
            source: "error".to_string(),
            error: Some(e.user_message()),
            models: Vec::new(),
        },
    }
}

fn write_output(json: &str, options: &DumpOptions) -> Result<(), String> {
    if options.stdout {
        println!("{json}");
        return Ok(());
    }
    if let Some(parent) = options.output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create output dir {}: {e}", parent.display()))?;
    }
    std::fs::write(&options.output_path, json)
        .map_err(|e| format!("write catalog dump {}: {e}", options.output_path.display()))?;
    eprintln!("Wrote {}", options.output_path.display());
    Ok(())
}

/// Runs the `llm-dump-models` subcommand.
pub async fn run(args: &[String]) -> Result<(), String> {
    let options = parse_options(args)?;
    let creds = router_credentials_from_env();
    let router = build_router(&creds, "ollama");

    let mut providers = BTreeMap::new();
    for provider_id in DUMP_PROVIDERS {
        let dump = fetch_provider_models(&router, provider_id).await;
        if dump.error.is_some() {
            warn!(
                provider = provider_id,
                error = dump.error.as_deref().unwrap_or(""),
                "llm catalog dump skipped or failed for provider"
            );
        }
        providers.insert(provider_id.to_string(), dump);
    }

    let catalog = CatalogDump {
        fetched_at: Utc::now().to_rfc3339(),
        providers,
    };
    let json = serde_json::to_string_pretty(&catalog)
        .map_err(|e| format!("serialize catalog dump: {e}"))?;
    write_output(&json, &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_options_defaults_to_catalog_file() {
        let opts = parse_options(&[]).unwrap();
        assert!(!opts.stdout);
        assert_eq!(opts.output_path, PathBuf::from(DEFAULT_OUTPUT));
    }

    #[test]
    fn parse_options_stdout_flag() {
        let opts = parse_options(&["--stdout".to_string()]).unwrap();
        assert!(opts.stdout);
    }
}
