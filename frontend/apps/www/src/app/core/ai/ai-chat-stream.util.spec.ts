// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vitest';
import {
  appendPhaseErrorSection,
  buildPartialStreamFailureContent,
  formatEmptyStreamMessage,
  formatPhaseModelLabel,
  humanizeChatStreamPhase,
  mapStreamErrorMessage,
  markFlowStepsAnswered,
  normalizeStreamBlockPhase,
  parseChatMessageSectionTitle,
  serializeStreamingBlocks,
} from './ai-chat-stream.util';

describe('ai-chat-stream.util', () => {
  it('humanizes known stream phases', () => {
    expect(humanizeChatStreamPhase('pattern_vision')).toBe('Pattern vision');
    expect(humanizeChatStreamPhase('chat_loading')).toBe('Loading model');
  });

  it('normalizes chat_loading to chat', () => {
    expect(normalizeStreamBlockPhase('chat_loading')).toBe('chat');
    expect(normalizeStreamBlockPhase(undefined)).toBeUndefined();
  });

  it('parses section header lines without provider', () => {
    expect(parseChatMessageSectionTitle('Chat synthesis (gpt-4)')).toEqual({
      phase: 'Chat synthesis',
      model: 'gpt-4',
    });
  });

  it('parses section headers with provider and model', () => {
    expect(
      parseChatMessageSectionTitle(
        'Finance analysis (OpenRouter · gpt-4o-mini)',
      ),
    ).toEqual({
      phase: 'Finance analysis',
      provider: 'OpenRouter',
      model: 'gpt-4o-mini',
    });
  });

  it('formats phase labels with provider before model', () => {
    expect(
      formatPhaseModelLabel(
        'finance',
        'gpt-4o-mini',
        humanizeChatStreamPhase,
        'openrouter',
      ),
    ).toBe('Finance analysis · OpenRouter · gpt-4o-mini');
  });

  it('serializes streaming blocks with provider in header', () => {
    const text = serializeStreamingBlocks(
      [
        {
          phase: 'finance',
          model: 'gpt-4o-mini',
          provider: 'openrouter',
          content: 'Hello',
        },
      ],
      humanizeChatStreamPhase,
    );
    expect(text).toContain('Finance analysis (OpenRouter · gpt-4o-mini)');
    expect(text).toContain('Hello');
  });

  it('serializes streaming blocks without provider', () => {
    const text = serializeStreamingBlocks(
      [{ phase: 'chat', model: 'gpt-4', content: 'Hello' }],
      humanizeChatStreamPhase,
    );
    expect(text).toContain('Chat synthesis (gpt-4)');
    expect(text).toContain('Hello');
  });

  it('formats empty stream message for cloud providers', () => {
    const msg = formatEmptyStreamMessage(
      [{ phase: 'finance', model: 'gpt-4o-mini', provider: 'openrouter' }],
      { provider: 'groq', model: 'gpt-4' },
    );
    expect(msg).toContain('OpenRouter');
    expect(msg).toContain('gpt-4o-mini');
    expect(msg).not.toContain('Ollama');
  });

  it('maps auth errors to settings hint', () => {
    expect(mapStreamErrorMessage(new Error('401 Unauthorized'))).toContain(
      'API key',
    );
  });

  it('appends phase error section with same header shape as success', () => {
    const text = appendPhaseErrorSection(
      'Finance analysis (Groq · gpt-4o-mini)\nDone',
      { phase: 'chat', provider: 'groq', model: 'gpt-4o-mini' },
      'groq 413 Payload Too Large',
      humanizeChatStreamPhase,
    );
    expect(text).toContain('Finance analysis (Groq · gpt-4o-mini)');
    expect(text).toContain('Chat synthesis (Groq · gpt-4o-mini)');
    expect(text).toContain('groq 413 Payload Too Large');
    expect(text).not.toContain('Chat synthesis failed:');
  });

  it('builds partial failure content when chat block missing', () => {
    const content = buildPartialStreamFailureContent(
      [
        {
          phase: 'finance',
          model: 'gpt-4o-mini',
          provider: 'groq',
          content: 'Analysis text',
        },
      ],
      [
        {
          phase: 'finance',
          model: 'gpt-4o-mini',
          provider: 'groq',
          state: 'answered',
          inputTokens: 3928,
          usageInputTokens: 3944,
        },
        {
          phase: 'chat',
          model: 'gpt-4o-mini',
          provider: 'groq',
          state: 'thinking',
          inputTokens: 5557,
        },
      ],
      'tokens_limit_reached',
      humanizeChatStreamPhase,
    );
    expect(content).toContain('Finance analysis (Groq · gpt-4o-mini)');
    expect(content).toContain('Chat synthesis (Groq · gpt-4o-mini)');
    expect(content).toContain('tokens_limit_reached');
    expect(content).not.toContain('Chat synthesis failed:');
  });

  it('marks thinking flow steps answered', () => {
    const flow = markFlowStepsAnswered([
      {
        phase: 'finance',
        model: 'gpt-4o-mini',
        state: 'answered',
      },
      {
        phase: 'chat',
        model: 'gpt-4o-mini',
        state: 'thinking',
        inputTokens: 5557,
      },
    ]);
    expect(flow[1].state).toBe('answered');
  });
});
