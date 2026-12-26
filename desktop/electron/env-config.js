// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

const fs = require("fs");
const path = require("path");

/**
 * Parses KEY=VALUE lines from a dotenv file (no variable expansion).
 * @param {string} content
 * @returns {Record<string, string>}
 */
function parseEnvFile(content) {
  /** @type {Record<string, string>} */
  const out = {};
  for (const line of content.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) {
      continue;
    }
    const eq = trimmed.indexOf("=");
    if (eq <= 0) {
      continue;
    }
    const key = trimmed.slice(0, eq).trim();
    if (!key) {
      continue;
    }
    let value = trimmed.slice(eq + 1).trim();
    if (
      (value.startsWith('"') && value.endsWith('"')) ||
      (value.startsWith("'") && value.endsWith("'"))
    ) {
      value = value.slice(1, -1);
    }
    out[key] = value;
  }
  return out;
}

/**
 * @param {() => string} repoRoot
 * @param {boolean} isPackaged
 * @param {string | undefined} resourcesPath
 * @returns {string | null}
 */
function resolveBackendEnvPath(repoRoot, isPackaged, resourcesPath) {
  if (isPackaged && resourcesPath) {
    const bundled = path.join(resourcesPath, "backend.env");
    if (fs.existsSync(bundled)) {
      return bundled;
    }
  }
  const devEnv = path.join(repoRoot(), "backend", ".env");
  if (fs.existsSync(devEnv)) {
    return devEnv;
  }
  return null;
}

/**
 * Loads backend/.env (or packaged resources/backend.env) for sidecar processes.
 * @param {object} options
 * @param {() => string} options.repoRoot
 * @param {boolean} options.isPackaged
 * @param {string | undefined} options.resourcesPath
 * @returns {{ vars: Record<string, string>, path: string | null }}
 */
function loadBackendEnv(options) {
  const envPath = resolveBackendEnvPath(
    options.repoRoot,
    options.isPackaged,
    options.resourcesPath,
  );
  if (!envPath) {
    return { vars: {}, path: null };
  }
  try {
    const vars = parseEnvFile(fs.readFileSync(envPath, "utf8"));
    return { vars, path: envPath };
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    console.error(`[env] Failed to read ${envPath}: ${message}`);
    return { vars: {}, path: envPath };
  }
}

/**
 * Env keys passed from backend/.env to the Rust API sidecar (MCP, finance layer).
 * @type {readonly string[]}
 */
const SIDECAR_ENV_KEYS = [
  "MCP_ENABLED",
  "FINANCE_LLM_ENABLED",
  "MCP_CORS_ENABLED",
];

/**
 * Slack feedback env keys forwarded to the Rust API sidecar.
 * @type {readonly string[]}
 */
const FEEDBACK_ENV_KEYS = ["SLACK_BOT_TOKEN", "SLACK_OPENTRADING_CHANNEL_ID"];

/**
 * Env keys used by the LLM provider registry (for startup logging only).
 * @type {readonly string[]}
 */
const LLM_PROVIDER_ENV_KEYS = [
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

/**
 * @param {Record<string, string>} vars
 * @returns {Record<string, string>}
 */
function pickSidecarEnvVars(vars) {
  /** @type {Record<string, string>} */
  const out = {};
  for (const key of SIDECAR_ENV_KEYS) {
    const value = vars[key];
    if (typeof value === "string" && value.trim().length > 0) {
      out[key] = value.trim();
    }
  }
  return out;
}

/**
 * @param {Record<string, string>} vars
 * @returns {Record<string, string>}
 */
function pickFeedbackEnvVars(vars) {
  /** @type {Record<string, string>} */
  const out = {};
  for (const key of FEEDBACK_ENV_KEYS) {
    const value = vars[key];
    if (typeof value === "string" && value.trim().length > 0) {
      out[key] = value.trim();
    }
  }
  return out;
}

/**
 * @param {Record<string, string>} vars
 * @returns {string[]}
 */
function configuredFeedbackEnvKeys(vars) {
  return FEEDBACK_ENV_KEYS.filter((key) => {
    const value = vars[key];
    return typeof value === "string" && value.trim().length > 0;
  });
}

/**
 * @param {Record<string, string>} vars
 * @returns {Record<string, string>}
 */
function pickLlmEnvVars(vars) {
  /** @type {Record<string, string>} */
  const out = {};
  for (const key of LLM_PROVIDER_ENV_KEYS) {
    const value = vars[key];
    if (typeof value === "string" && value.trim().length > 0) {
      out[key] = value.trim();
    }
  }
  return out;
}

/**
 * @param {Record<string, string>} vars
 * @returns {string[]}
 */
function configuredLlmEnvKeys(vars) {
  return LLM_PROVIDER_ENV_KEYS.filter((key) => {
    const value = vars[key];
    return typeof value === "string" && value.trim().length > 0;
  });
}

module.exports = {
  parseEnvFile,
  loadBackendEnv,
  pickLlmEnvVars,
  pickSidecarEnvVars,
  pickFeedbackEnvVars,
  configuredLlmEnvKeys,
  configuredFeedbackEnvKeys,
  LLM_PROVIDER_ENV_KEYS,
  SIDECAR_ENV_KEYS,
  FEEDBACK_ENV_KEYS,
};
