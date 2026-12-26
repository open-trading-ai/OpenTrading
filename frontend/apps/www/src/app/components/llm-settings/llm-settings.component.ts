// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

import {
  ChangeDetectorRef,
  Component,
  computed,
  effect,
  inject,
  input,
  output,
  signal,
  ViewEncapsulation,
} from '@angular/core';
import { FormsModule } from '@angular/forms';
import { ModalComponent } from '../modal/modal.component';
import { LlmCredentialsService } from '../../core/ai/llm-credentials.service';
import { LlmChatService } from '../../core/ai/llm-chat.service';
import {
  formatLlmProviderLabel,
  LLM_KEY_PROVIDER_IDS,
  type LlmProviderId,
} from '../../core/constants/llm-providers.constants';

type TestState = 'idle' | 'ok' | 'error';

const TEST_PROGRESS_MIN_MS = 500;

/** LlmSettingsComponent — public API. */
@Component({
  selector: 'app-llm-settings',
  standalone: true,
  imports: [ModalComponent, FormsModule],
  templateUrl: './llm-settings.component.html',
  styleUrl: './llm-settings.component.scss',
  encapsulation: ViewEncapsulation.None,
})
export class LlmSettingsComponent {
  readonly isOpen = input.required<boolean>();
  readonly closed = output<void>();

  private readonly credentials = inject(LlmCredentialsService);
  private readonly llmChat = inject(LlmChatService);
  private readonly cdr = inject(ChangeDetectorRef);

  protected readonly ollamaUrl = signal('');
  protected readonly openaiKey = signal('');
  protected readonly anthropicKey = signal('');
  protected readonly customBaseUrl = signal('');
  protected readonly customApiKey = signal('');
  protected readonly mistralKey = signal('');
  protected readonly zaiKey = signal('');
  protected readonly providerKeyDrafts = signal<Record<string, string>>({});
  protected readonly showKeyFor = signal<Record<string, boolean>>({});

  protected readonly keyProviders = LLM_KEY_PROVIDER_IDS;

  protected readonly freeKeyProviders = computed(() =>
    this.keyProviders.filter((id) =>
      ['groq', 'openrouter', 'gemini', 'cerebras', 'huggingface'].includes(id),
    ),
  );

  protected readonly paidKeyProviders = computed(() =>
    this.keyProviders.filter((id) =>
      ['cohere', 'xai', 'moonshot'].includes(id),
    ),
  );

  protected readonly testState = signal<Record<string, TestState>>({});
  protected readonly testError = signal<Record<string, string | null>>({});
  protected readonly testingProviderId = signal<LlmProviderId | null>(null);

  private modalWasOpen = false;

  /** Constructs the instance. */
  constructor() {
    effect(() => {
      const open = this.isOpen();
      if (open && !this.modalWasOpen) {
        this.loadFromCredentials();
        this.resetTestStates();
      }
      this.modalWasOpen = open;
    });
  }

  protected providerLabel(id: LlmProviderId): string {
    return formatLlmProviderLabel(id);
  }

  protected providerKey(id: LlmProviderId): string {
    if (id === 'openai') return this.openaiKey();
    if (id === 'anthropic') return this.anthropicKey();
    if (id === 'custom') return this.customApiKey();
    return this.providerKeyDrafts()[id] ?? '';
  }

  protected setProviderKey(id: LlmProviderId, value: string): void {
    if (id === 'openai') {
      this.openaiKey.set(value);
      return;
    }
    if (id === 'anthropic') {
      this.anthropicKey.set(value);
      return;
    }
    if (id === 'custom') {
      this.customApiKey.set(value);
      return;
    }
    this.providerKeyDrafts.update((m) => ({ ...m, [id]: value }));
  }

  protected setMistralKey(value: string): void {
    this.mistralKey.set(value);
    this.providerKeyDrafts.update((m) => ({
      ...m,
      mistral: value,
      'mistral-scale': value,
    }));
  }

  protected setZaiKey(value: string): void {
    this.zaiKey.set(value);
    this.providerKeyDrafts.update((m) => ({
      ...m,
      zai: value,
      'zai-pro': value,
    }));
  }

  protected isKeyVisible(id: string): boolean {
    return this.showKeyFor()[id] === true;
  }

  protected toggleKeyVisible(id: string): void {
    this.showKeyFor.update((m) => ({ ...m, [id]: !m[id] }));
  }

  protected testErrorFor(id: string): string | null {
    return this.testError()[id] ?? null;
  }

  protected isTestingProvider(id: LlmProviderId): boolean {
    return this.testingProviderId() === id;
  }

  protected testButtonLabel(id: LlmProviderId): string {
    return this.isTestingProvider(id) ? 'Testing...' : 'Test connection';
  }

  private showTesting(provider: LlmProviderId): void {
    this.testingProviderId.set(provider);
    this.cdr.markForCheck();
    this.cdr.detectChanges();
  }

  private hideTesting(): void {
    this.testingProviderId.set(null);
    this.cdr.markForCheck();
    this.cdr.detectChanges();
  }

  protected onCancel(): void {
    this.closed.emit();
  }

  protected onSave(): void {
    this.persistDrafts();
    this.closed.emit();
  }

  protected testProvider(provider: LlmProviderId): void {
    if (this.testingProviderId() === provider) {
      return;
    }
    this.persistDrafts();
    const creds = this.credentials.getRequestCredentials();
    this.testError.update((m) => ({ ...m, [provider]: null }));
    this.testState.update((m) => ({ ...m, [provider]: 'idle' }));
    this.showTesting(provider);
    const startedAt = Date.now();

    const finishTest = (state: 'ok' | 'error', error: string | null): void => {
      this.hideTesting();
      this.testState.update((m) => ({ ...m, [provider]: state }));
      this.testError.update((m) => ({ ...m, [provider]: error }));
    };

    const finishAfterMinDelay = (
      state: 'ok' | 'error',
      error: string | null,
    ): void => {
      const elapsed = Date.now() - startedAt;
      const waitMs = Math.max(0, TEST_PROGRESS_MIN_MS - elapsed);
      if (waitMs === 0) {
        finishTest(state, error);
        return;
      }
      setTimeout(() => finishTest(state, error), waitMs);
    };

    this.llmChat.testProvider(provider, creds).subscribe({
      next: (res) => {
        finishAfterMinDelay(
          res.ok ? 'ok' : 'error',
          res.ok ? null : (res.error ?? 'Connection failed'),
        );
      },
      error: () => {
        finishAfterMinDelay('error', 'Request failed');
      },
    });
  }

  private loadFromCredentials(): void {
    this.ollamaUrl.set(this.credentials.getOllamaUrl());
    this.openaiKey.set(this.credentials.getOpenAiKey());
    this.anthropicKey.set(this.credentials.getAnthropicKey());
    this.customBaseUrl.set(this.credentials.getCustomBaseUrl());
    this.customApiKey.set(this.credentials.getCustomApiKey());
    const drafts: Record<string, string> = {};
    for (const id of this.keyProviders) {
      if (
        id !== 'openai' &&
        id !== 'anthropic' &&
        id !== 'custom' &&
        id !== 'mistral' &&
        id !== 'mistral-scale' &&
        id !== 'zai' &&
        id !== 'zai-pro'
      ) {
        drafts[id] = this.credentials.getProviderKey(id);
      }
    }
    const mistral =
      this.credentials.getProviderKey('mistral') ||
      this.credentials.getProviderKey('mistral-scale');
    this.mistralKey.set(mistral);
    drafts['mistral'] = mistral;
    drafts['mistral-scale'] = mistral;
    const zai =
      this.credentials.getProviderKey('zai') ||
      this.credentials.getProviderKey('zai-pro');
    this.zaiKey.set(zai);
    drafts['zai'] = zai;
    drafts['zai-pro'] = zai;
    this.providerKeyDrafts.set(drafts);
  }

  private persistDrafts(): void {
    this.credentials.setOllamaUrl(this.ollamaUrl());
    this.credentials.setOpenAiKey(this.openaiKey());
    this.credentials.setAnthropicKey(this.anthropicKey());
    this.credentials.setCustomBaseUrl(this.customBaseUrl());
    this.credentials.setCustomApiKey(this.customApiKey());
    for (const id of this.keyProviders) {
      if (
        id !== 'openai' &&
        id !== 'anthropic' &&
        id !== 'custom' &&
        id !== 'mistral' &&
        id !== 'mistral-scale' &&
        id !== 'zai' &&
        id !== 'zai-pro'
      ) {
        this.credentials.setProviderKey(id, this.providerKeyDrafts()[id] ?? '');
      }
    }
    const mistral = this.mistralKey();
    this.credentials.setProviderKey('mistral', mistral);
    this.credentials.setProviderKey('mistral-scale', mistral);
    const zai = this.zaiKey();
    this.credentials.setProviderKey('zai', zai);
    this.credentials.setProviderKey('zai-pro', zai);
  }

  private resetTestStates(): void {
    this.testingProviderId.set(null);
    this.testState.set({});
    this.testError.set({});
  }
}
