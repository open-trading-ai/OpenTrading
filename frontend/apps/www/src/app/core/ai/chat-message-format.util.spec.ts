// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

import {
  formatProseMarkdown,
  hasProseMarkdown,
  looksLikeProviderErrorMessage,
  normalizeChatMessageContent,
  trimChatMessageLeading,
} from './chat-message-format.util';

describe('trimChatMessageLeading', () => {
  it('strips leading whitespace and nbsp', () => {
    expect(trimChatMessageLeading('\n\n  hello')).toBe('hello');
    expect(trimChatMessageLeading('\u00a0\u200bAnswer')).toBe('Answer');
  });

  it('returns empty string when only whitespace', () => {
    expect(trimChatMessageLeading('  \n')).toBe('');
  });
});

describe('chat-message-format.util prose markdown', () => {
  it('detects common prose markdown markers', () => {
    expect(hasProseMarkdown('- Bias: bearish')).toBe(true);
    expect(hasProseMarkdown('### Risk / Reward')).toBe(true);
    expect(hasProseMarkdown('* Entry window')).toBe(true);
    expect(hasProseMarkdown('**bold** text')).toBe(true);
    expect(hasProseMarkdown('Plain answer with no formatting.')).toBe(false);
  });

  it('renders bullet list items', () => {
    const html = formatProseMarkdown(
      '- Bias: The overall bias remains bearish.',
    );
    expect(html).toContain('<ul>');
    expect(html).toContain('<li>Bias: The overall bias remains bearish.</li>');
  });

  it('renders headings', () => {
    const html = formatProseMarkdown('### Risk / Reward');
    expect(html).toContain('<h3>Risk / Reward</h3>');
  });

  it('renders asterisk bullets', () => {
    const html = formatProseMarkdown('* Entry window – 312 – 320 USDT');
    expect(html).toContain('<ul>');
    expect(html).toContain('<li>Entry window – 312 – 320 USDT</li>');
  });

  it('renders bold inline text', () => {
    const html = formatProseMarkdown('**Trading Plan**');
    expect(html).toContain('<strong>Trading Plan</strong>');
  });

  it('escapes raw HTML in input', () => {
    const html = formatProseMarkdown('<script>alert(1)</script>');
    expect(html).not.toContain('<script>');
    expect(html).toContain('&lt;script&gt;');
  });

  it('renders plain text without breaking', () => {
    const html = formatProseMarkdown('Plain answer with no formatting.');
    expect(html).toContain('Plain answer with no formatting.');
  });
});

describe('normalizeChatMessageContent', () => {
  const inlinePlan =
    '{"direction":"LONG","entry":"$62,850 - $63,050","targets":["$63,500","$64,000","$64,500"],"invalidation":"Below $62,300","timing":"T1 within 3–5 days"}';

  it('wraps inline minified plan JSON in a fenced pretty block', () => {
    const out = normalizeChatMessageContent(`Plan:\n${inlinePlan}`);
    expect(out).toContain('```json');
    expect(out).toContain('"direction": "LONG"');
    expect(out).toContain('"entry": "$62,850 - $63,050"');
    expect(out).toContain('```');
    expect(out).not.toContain(inlinePlan);
  });

  it('detects JSON with spaces after opening brace', () => {
    const inline =
      '{ "direction": "Short", "entry": "near 63173", "targets": ["61601"], "invalidation": "above 64744", "timing": "4h" }';
    const out = normalizeChatMessageContent(inline);
    expect(out).toContain('```json');
    expect(out).toContain('"direction": "Short"');
    expect(out).not.toContain('{ "direction": "Short"');
  });

  it('preserves prose and fences inline JSON separately', () => {
    const out = normalizeChatMessageContent(
      `- Bias: bullish\n- Risk: low\n${inlinePlan}`,
    );
    expect(out).toContain('- Bias: bullish');
    expect(out).toContain('- Risk: low');
    expect(out).toContain('```json');
    expect(out).toContain('"direction": "LONG"');
  });

  it('leaves already-fenced pretty JSON structurally fenced', () => {
    const fenced = '```json\n{\n  "direction": "LONG"\n}\n```';
    const out = normalizeChatMessageContent(fenced);
    expect(out).toContain('```json');
    expect(out).toContain('"direction": "LONG"');
  });

  it('pretty-prints minified JSON inside existing fences', () => {
    const fenced = `\`\`\`json\n${inlinePlan}\n\`\`\``;
    const out = normalizeChatMessageContent(fenced);
    expect(out).toContain('"direction": "LONG"');
    expect(out).not.toContain(inlinePlan);
  });

  it('leaves invalid brace sequences in prose untouched', () => {
    const out = normalizeChatMessageContent('{not json}');
    expect(out).toBe('{not json}');
  });

  it('fences multiple inline JSON objects independently', () => {
    const out = normalizeChatMessageContent('{"a":1}{"b":2}');
    const fenceCount = (out.match(/```json/g) ?? []).length;
    expect(fenceCount).toBe(2);
    expect(out).toContain('"a": 1');
    expect(out).toContain('"b": 2');
  });

  it('does not modify content inside non-json fenced blocks', () => {
    const fenced = '```javascript\nconst x = {a:1};\n```';
    const out = normalizeChatMessageContent(fenced);
    expect(out).toContain('```javascript');
    expect(out).toContain('const x = {a:1};');
  });

  it('leaves provider error bodies untouched', () => {
    const err =
      'Finance analysis failed: groq 400 Bad Request: {"error":{"message":"filtered","code":"content_filter","innererror":{"content_filter_result":{"hate":{"filtered":false,"severity":"safe"}}}}}';
    const out = normalizeChatMessageContent(err);
    expect(out).toBe(err);
    expect(out).not.toContain('```json');
  });

  it('does not split nested JSON inside a failed outer object', () => {
    const broken =
      'prefix {"error":{"nested":{"filtered":false,"severity":"safe"}},truncated';
    const out = normalizeChatMessageContent(broken);
    expect(out).not.toContain('```json');
    expect(out).toContain('{"filtered":false,"severity":"safe"}');
  });
});

describe('looksLikeProviderErrorMessage', () => {
  it('detects finance failure prefix with HTTP status', () => {
    expect(
      looksLikeProviderErrorMessage(
        'Finance analysis failed: groq 400 Bad Request: {"error":{}}',
      ),
    ).toBe(true);
  });

  it('detects content filter markers', () => {
    expect(
      looksLikeProviderErrorMessage('content_filter blocked this request'),
    ).toBe(true);
  });

  it('returns false for trading plan prose', () => {
    expect(
      looksLikeProviderErrorMessage(
        '{"direction":"LONG","entry":"$62,850","targets":["$63,500"],"invalidation":"Below $62,300"}',
      ),
    ).toBe(false);
  });
});
