// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

/**
 * Stubs Nest LLM catalog/status so AI chat e2e does not hit live providers.
 */

const FAKE_MODELS = [
  { id: 'fake-chat-1', name: 'Fake Chat 1' },
  { id: 'fake-chat-2', name: 'Fake Chat 2' },
];

const FAKE_VISION_MODELS = [{ id: 'fake-vision-1', name: 'Fake Vision 1' }];

/** Intercepts `/trading/llm/**` model and provider status GETs. */
export function stubLlmApis(options?: { visionEmpty?: boolean }): void {
  cy.intercept('GET', '**/trading/llm/providers**', {
    statusCode: 200,
    body: {
      providers: [
        { id: 'ollama', available: true },
        { id: 'groq', available: true },
        { id: 'zai', available: true },
      ],
    },
  }).as('llmProviders');

  cy.intercept('GET', '**/trading/llm/*/models**', (req) => {
    const emptyVision =
      options?.visionEmpty === true && /\/llm\/[^/]+\/models/.test(req.url);
    const isVisionish = /vision|llava/i.test(req.url);
    req.reply({
      statusCode: 200,
      body: {
        models:
          emptyVision || (options?.visionEmpty && isVisionish)
            ? []
            : options?.visionEmpty
              ? FAKE_MODELS
              : [...FAKE_MODELS, ...FAKE_VISION_MODELS],
      },
    });
  }).as('llmModels');
}
