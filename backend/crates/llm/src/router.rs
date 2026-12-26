// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! Router for dispatching chat requests to providers.

use crate::{ChatStream, LlmClient, LlmError, LlmMessage, LlmResponse, LlmToolDef};
use std::collections::HashMap;
use std::sync::Arc;

/// Provider id string (e.g. `ollama`, `groq`, `openai`).
pub type LlmProvider = String;

/// Holds registered clients keyed by provider id.
pub struct LlmRouter {
    clients: HashMap<String, Arc<dyn LlmClient>>,
    default: String,
}

impl LlmRouter {
    #[must_use]
    pub fn builder() -> LlmRouterBuilder {
        LlmRouterBuilder::default()
    }

    /// Returns the default provider id.
    #[must_use]
    pub fn default_provider(&self) -> &str {
        &self.default
    }

    /// Returns a registered client by provider id.
    #[must_use]
    pub fn client(&self, provider: &str) -> Option<Arc<dyn LlmClient>> {
        self.clients.get(provider).cloned()
    }

    /// Registered provider ids.
    #[must_use]
    pub fn provider_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.clients.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Run chat with the selected provider.
    ///
    /// # Errors
    /// Returns `LlmError::Provider` if the requested provider is not configured.
    pub async fn chat(
        &self,
        provider: &str,
        messages: &[LlmMessage],
        tools: Option<&[LlmToolDef]>,
        model: &str,
    ) -> Result<LlmResponse, LlmError> {
        let client = self
            .client(provider)
            .ok_or_else(|| LlmError::Provider(format!("LLM provider {provider} not configured")))?;
        Self::chat_with_retry(client, messages, tools, model).await
    }

    /// Run chat with the default provider.
    ///
    /// # Errors
    /// Returns `LlmError::Provider` if the default provider is not configured or chat fails.
    pub async fn chat_default(
        &self,
        messages: &[LlmMessage],
        tools: Option<&[LlmToolDef]>,
        model: &str,
    ) -> Result<LlmResponse, LlmError> {
        self.chat(&self.default, messages, tools, model).await
    }

    /// Stream chat chunks from the selected provider if supported.
    #[must_use]
    pub fn chat_stream(
        &self,
        provider: &str,
        messages: &[LlmMessage],
        model: &str,
    ) -> Option<ChatStream> {
        self.client(provider)
            .and_then(|c| c.chat_stream(messages, model))
    }

    async fn chat_with_retry(
        client: Arc<dyn LlmClient>,
        messages: &[LlmMessage],
        tools: Option<&[LlmToolDef]>,
        model: &str,
    ) -> Result<LlmResponse, LlmError> {
        match client.chat(messages, tools, model).await {
            Ok(resp) => Ok(resp),
            Err(e) if e.is_retryable() => {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                client.chat(messages, tools, model).await
            }
            Err(e) => Err(e),
        }
    }
}

#[derive(Default)]
pub struct LlmRouterBuilder {
    clients: HashMap<String, Arc<dyn LlmClient>>,
    default: Option<String>,
}

impl LlmRouterBuilder {
    #[must_use]
    pub fn register(mut self, provider_id: impl Into<String>, client: Arc<dyn LlmClient>) -> Self {
        self.clients.insert(provider_id.into(), client);
        self
    }

    /// Backward-compatible Ollama registration.
    #[must_use]
    pub fn ollama(self, client: Arc<dyn LlmClient>) -> Self {
        self.register("ollama", client)
    }

    /// Backward-compatible `OpenAI` registration.
    #[must_use]
    pub fn openai(self, client: Arc<dyn LlmClient>) -> Self {
        self.register("openai", client)
    }

    /// Backward-compatible Anthropic registration.
    #[must_use]
    pub fn anthropic(self, client: Arc<dyn LlmClient>) -> Self {
        self.register("anthropic", client)
    }

    #[must_use]
    pub fn default_provider(mut self, provider_id: impl Into<String>) -> Self {
        self.default = Some(provider_id.into());
        self
    }

    #[must_use]
    pub fn build(self) -> LlmRouter {
        let default = self.default.unwrap_or_else(|| "ollama".to_string());
        LlmRouter {
            clients: self.clients,
            default,
        }
    }
}
