// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

import { isDesktopShell } from './api.constants';

/** All selectable LLM provider ids (must match backend catalog). */
export const LLM_PROVIDER_IDS = [
  'ollama',
  'groq',
  'openrouter',
  'gemini',
  'cerebras',
  'huggingface',
  'zai',
  'mistral',
  'openai',
  'anthropic',
  'mistral-scale',
  'cohere',
  'xai',
  'moonshot',
  'zai-pro',
  'custom',
] as const;

export type LlmProviderId = (typeof LLM_PROVIDER_IDS)[number];

export interface LlmProviderGroup {
  label: string;
  ids: readonly LlmProviderId[];
}

export const LLM_PROVIDER_GROUPS: readonly LlmProviderGroup[] = [
  { label: 'Local', ids: ['ollama'] },
  {
    label: 'Free cloud',
    ids: [
      'groq',
      'openrouter',
      'gemini',
      'cerebras',
      'huggingface',
      'zai',
      'mistral',
    ],
  },
  {
    label: 'Paid',
    ids: [
      'openai',
      'anthropic',
      'mistral-scale',
      'cohere',
      'xai',
      'moonshot',
      'zai-pro',
    ],
  },
  { label: 'Custom', ids: ['custom'] },
];

/** Provider groups shown in the AI chat panel. */
export const AI_CHAT_PROVIDER_GROUPS: readonly LlmProviderGroup[] =
  LLM_PROVIDER_GROUPS;

/** Default provider: Gemini on desktop shell; Ollama for browser dev. */
export const DEFAULT_LLM_PROVIDER: LlmProviderId = isDesktopShell()
  ? 'gemini'
  : 'ollama';

/** Providers that use an API key field in settings (not Ollama URL). */
export const LLM_KEY_PROVIDER_IDS: readonly LlmProviderId[] = [
  'groq',
  'openrouter',
  'gemini',
  'cerebras',
  'huggingface',
  'zai',
  'mistral',
  'openai',
  'anthropic',
  'mistral-scale',
  'cohere',
  'xai',
  'moonshot',
  'zai-pro',
];

/** Whether is llm provider id. */
export function isLlmProviderId(value: string): value is LlmProviderId {
  return (LLM_PROVIDER_IDS as readonly string[]).includes(value);
}

const LLM_PROVIDER_LOGO_FILES: Record<LlmProviderId, string> = {
  ollama: 'ollama.svg',
  groq: 'groq.svg',
  openrouter: 'openrouter.svg',
  gemini: 'gemini.svg',
  cerebras: 'cerebras.svg',
  huggingface: 'huggingface.svg',
  zai: 'zai.svg',
  mistral: 'mistral.svg',
  openai: 'openai.svg',
  anthropic: 'anthropic.svg',
  'mistral-scale': 'mistral.svg',
  cohere: 'cohere.svg',
  xai: 'xai.svg',
  moonshot: 'moonshot.svg',
  'zai-pro': 'zai.svg',
  custom: 'custom.svg',
};

/** Public SVG path for the provider brand mark shown beside the provider select. */
export function llmProviderLogoSrc(id: LlmProviderId): string {
  return `svg/llm-providers/${LLM_PROVIDER_LOGO_FILES[id]}`;
}

/** Formats llm provider label. */
export function formatLlmProviderLabel(id: LlmProviderId): string {
  const labels: Record<LlmProviderId, string> = {
    ollama: 'Ollama',
    groq: 'Groq',
    openrouter: 'OpenRouter',
    gemini: 'Google Gemini',
    cerebras: 'Cerebras',
    huggingface: 'HuggingFace',
    zai: 'Z.ai (Free)',
    mistral: 'Mistral AI (Experiment)',
    openai: 'OpenAI',
    anthropic: 'Anthropic',
    'mistral-scale': 'Mistral AI (Scale)',
    cohere: 'Cohere',
    xai: 'xAI',
    moonshot: 'Moonshot AI (Kimi)',
    'zai-pro': 'Z.ai (Pro)',
    custom: 'Custom endpoint',
  };
  return labels[id] ?? id;
}
