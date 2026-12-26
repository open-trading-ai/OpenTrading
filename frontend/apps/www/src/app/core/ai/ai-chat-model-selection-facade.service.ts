// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

import { computed, inject, Injectable, signal } from '@angular/core';
import { finalize } from 'rxjs/operators';
import {
  LLM_PROVIDER_IDS,
  formatLlmProviderLabel,
  isLlmProviderId,
  type LlmProviderId,
} from '../constants/llm-providers.constants';
import {
  isModelRecommendedForRole,
  isVisionModel,
  type LlmModelOption,
} from '../constants/llm-models.constants';
import type { Conversation } from './conversation.service';
import { LlmCredentialsService } from './llm-credentials.service';
import { LlmModelsService } from './llm-models.service';
import {
  LLM_ROLES,
  type LlmRole,
  LlmPreferenceService,
} from './llm-preference.service';
import { LlmChatService } from './llm-chat.service';
import { ConversationService } from './conversation.service';
import { AiChatConversationFacadeService } from './ai-chat-conversation-facade.service';

export const PREFERRED_PROVIDER_FALLBACK: readonly LlmProviderId[] = [
  'gemini',
  'groq',
  'zai',
  'openrouter',
  'cerebras',
  'huggingface',
  'openai',
  'anthropic',
  'cohere',
  'xai',
  'moonshot',
  'ollama',
  'mistral',
];

export interface AiChatModelSelectionState {
  readonly currentFinanceProvider: () => LlmProviderId;
  readonly currentChatProvider: () => LlmProviderId;
  readonly currentVisionProvider: () => LlmProviderId;
  readonly currentModel: () => string | null;
  readonly currentFinanceModel: () => string | null;
  readonly currentVisionModel: () => string | null;
  readonly selectedChatModelId: () => string;
  readonly selectedFinanceModelId: () => string;
  readonly selectedVisionModelId: () => string;
  readonly selectedConversation: () => Conversation | null;
  readonly modelsLoading: () => boolean;
  readonly userPinnedRoleProviders: () => Partial<Record<LlmRole, boolean>>;
}

export interface AiChatModelSelectionMutators {
  setCurrentFinanceProvider(value: LlmProviderId): void;
  setCurrentChatProvider(value: LlmProviderId): void;
  setCurrentVisionProvider(value: LlmProviderId): void;
  setCurrentModel(value: string | null): void;
  setCurrentFinanceModel(value: string | null): void;
  setCurrentVisionModel(value: string | null): void;
  setErrorMessage(value: string | null): void;
  setProviderModelsError(value: string | null): void;
  setUserPinnedRoleProvider(role: LlmRole, value: boolean): void;
  updateConversations(updater: (list: Conversation[]) => Conversation[]): void;
  setSelectedConversation(value: Conversation): void;
}

/** Provider/model list loading and selection handlers. */
@Injectable({
  providedIn: 'root',
})
export class AiChatModelSelectionFacadeService {
  private readonly llmPreference = inject(LlmPreferenceService);
  private readonly llmCredentials = inject(LlmCredentialsService);
  private readonly llmModelsService = inject(LlmModelsService);
  private readonly llmChatService = inject(LlmChatService);
  private readonly conversationService = inject(ConversationService);
  private readonly conversationFacade = inject(AiChatConversationFacadeService);

  readonly modelsByProvider = signal<
    Partial<Record<LlmProviderId, LlmModelOption[]>>
  >({});
  private readonly loadingProviders = signal<ReadonlySet<LlmProviderId>>(
    new Set(),
  );
  readonly modelsLoading = computed(() => this.loadingProviders().size > 0);
  readonly providerModelsSource = signal<'api' | 'error' | 'cache'>('cache');
  readonly providerAvailability = signal<
    Partial<Record<LlmProviderId, boolean>>
  >({});
  readonly illustrationServiceAvailable = signal(false);
  readonly illustrationServiceLabel = signal<string | null>(null);

  private readonly modelsRequestTokenByProvider = new Map<
    LlmProviderId,
    number
  >();
  private readonly providerFetchSource = signal<
    Partial<Record<LlmProviderId, 'api' | 'error' | 'cache'>>
  >({});

  /** Model options for provider. */
  modelOptionsForProvider(provider: LlmProviderId): LlmModelOption[] {
    const live = this.modelsByProvider()[provider];
    if (live !== undefined) {
      return live;
    }
    return this.llmModelsService.getCachedModels(provider);
  }

  /** Selects ed model from options. */
  selectedModelFromOptions(
    options: LlmModelOption[],
    current: string | null,
  ): string {
    const trimmed = current?.trim() ?? '';
    if (trimmed.length > 0) {
      if (options.length === 0 || options.some((opt) => opt.id === trimmed)) {
        return trimmed;
      }
    }
    if (options.length === 0) {
      return '';
    }
    return options[0].id;
  }

  /** Vision model options for provider. */
  visionModelOptionsForProvider(provider: LlmProviderId): LlmModelOption[] {
    return this.modelOptionsForProvider(provider).filter((m) =>
      isVisionModel(m),
    );
  }

  /** Whether is illustration available. */
  isIllustrationAvailable(): boolean {
    return this.illustrationServiceAvailable();
  }

  private applyIllustrationStatus(
    status: { available?: boolean; label?: string; model?: string } | undefined,
  ): void {
    this.illustrationServiceAvailable.set(status?.available === true);
    this.illustrationServiceLabel.set(
      status?.label?.trim() || status?.model?.trim() || null,
    );
  }

  /** Refresh illustration service. */
  refreshIllustrationService(): void {
    this.llmChatService.getIllustrationStatus().subscribe({
      next: (status) => this.applyIllustrationStatus(status),
      error: () => {
        this.illustrationServiceAvailable.set(false);
        this.illustrationServiceLabel.set(null);
      },
    });
  }

  /** Provider label. */
  providerLabel(id: LlmProviderId): string {
    return formatLlmProviderLabel(id);
  }

  /** Whether is provider configured. */
  isProviderConfigured(
    id: LlmProviderId,
    availability: Partial<Record<LlmProviderId, boolean>>,
  ): boolean {
    const configured = availability[id];
    if (configured !== undefined) {
      return configured;
    }
    return id === 'ollama';
  }

  /** Builds provider configured map. */
  buildProviderConfiguredMap(
    backendProviders?: { id: string; available: boolean }[],
  ): Partial<Record<LlmProviderId, boolean>> {
    const map: Partial<Record<LlmProviderId, boolean>> = {};

    for (const id of LLM_PROVIDER_IDS) {
      if (id !== 'ollama' && this.llmCredentials.hasProviderKey(id)) {
        map[id] = true;
      }
    }

    if (backendProviders) {
      for (const entry of backendProviders) {
        if (!isLlmProviderId(entry.id)) {
          continue;
        }
        if (entry.id === 'ollama') {
          map.ollama = entry.available;
          continue;
        }
        if (entry.available) {
          map[entry.id] = true;
        }
      }
    }

    if (map.ollama === undefined) {
      map.ollama = true;
    }

    return map;
  }

  /** Refresh provider availability. */
  refreshProviderAvailability(
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
    attempt = 0,
  ): void {
    const creds = this.llmCredentials.getRequestCredentials();
    this.llmChatService.getProvidersWithCredentials(creds).subscribe({
      next: (res) => {
        const map = this.buildProviderConfiguredMap(res.providers);
        this.providerAvailability.set(map);
        this.applyIllustrationStatus(res.illustration);
        this.maybeAutoSelectProviders(map, state, mutators);
        this.ensureActiveProviderModels(state, mutators);
      },
      error: () => {
        const map = this.buildProviderConfiguredMap();
        this.providerAvailability.set(map);
        if (attempt < 8) {
          setTimeout(
            () =>
              this.refreshProviderAvailability(state, mutators, attempt + 1),
            1500,
          );
          return;
        }
        this.maybeAutoSelectProviders(map, state, mutators);
        this.ensureActiveProviderModels(state, mutators);
      },
    });
  }

  /** Ensures active provider models. */
  ensureActiveProviderModels(
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    const providers = new Set<LlmProviderId>([
      state.currentFinanceProvider(),
      state.currentChatProvider(),
      state.currentVisionProvider(),
    ]);
    const sources = this.providerFetchSource();
    for (const provider of providers) {
      const options = this.modelOptionsForProvider(provider);
      const source = sources[provider];
      const needsFetch = options.length === 0 || source === 'error';
      if (needsFetch) {
        this.loadProviderModels(provider, true, state, mutators);
      }
    }
  }

  /** Maybe auto select providers. */
  maybeAutoSelectProviders(
    map: Partial<Record<LlmProviderId, boolean>>,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    const pinned = state.userPinnedRoleProviders();
    for (const role of LLM_ROLES) {
      if (pinned[role]) {
        continue;
      }
      const current = this.providerForRole(state, role);
      const currentAvailable = map[current] ?? current === 'ollama';
      if (currentAvailable) {
        continue;
      }
      const next = PREFERRED_PROVIDER_FALLBACK.find((id) => map[id] ?? false);
      if (next && next !== current) {
        this.selectRoleProvider(role, next, state, mutators);
      }
    }
  }

  /** Selects finance provider. */
  selectFinanceProvider(
    provider: LlmProviderId,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    this.selectRoleProvider('finance', provider, state, mutators);
  }

  /** Selects chat provider. */
  selectChatProvider(
    provider: LlmProviderId,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    this.selectRoleProvider('chat', provider, state, mutators);
  }

  /** Selects vision provider. */
  selectVisionProvider(
    provider: LlmProviderId,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    this.selectRoleProvider('vision', provider, state, mutators);
  }

  private selectRoleProvider(
    role: LlmRole,
    provider: LlmProviderId,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    mutators.setUserPinnedRoleProvider(role, true);
    mutators.setErrorMessage(null);
    mutators.setProviderModelsError(null);

    this.setProviderForRole(mutators, role, provider);
    this.llmPreference.setRoleProvider(role, provider);
    const restored = this.llmPreference.getModelForRoleProvider(role, provider);
    this.setModelForRole(mutators, role, restored);

    const cached = this.llmModelsService.getCachedModels(provider);
    this.setModelsForProvider(provider, cached, true, state, mutators);
    this.loadProviderModels(provider, true, state, mutators);

    const conv = state.selectedConversation();
    if (conv) {
      this.persistConversationLlmFromState(conv.id, state);
      if (role === 'chat') {
        const chatModel = state.selectedChatModelId();
        const nextConv = {
          ...conv,
          provider,
          model: chatModel.length > 0 ? chatModel : undefined,
        };
        mutators.updateConversations((list) =>
          list.map((c) => (c.id === conv.id ? nextConv : c)),
        );
        mutators.setSelectedConversation(nextConv);
        if (chatModel.length > 0) {
          this.conversationService
            .updateMetadata(conv.id, provider, chatModel)
            .subscribe();
        }
      }
    }
  }

  /** Selects chat model. */
  selectChatModel(
    value: string,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    const trimmed = value.trim();
    const model = trimmed.length > 0 ? trimmed : null;
    mutators.setCurrentModel(model);
    this.llmPreference.setRoleModel('chat', model);
    const conv = state.selectedConversation();
    if (conv) {
      this.persistConversationLlmFromState(conv.id, state);
      const nextConv = {
        ...conv,
        provider: state.currentChatProvider(),
        model: model ?? undefined,
      };
      mutators.updateConversations((list) =>
        list.map((c) => (c.id === conv.id ? nextConv : c)),
      );
      this.conversationService
        .updateMetadata(
          conv.id,
          state.currentChatProvider(),
          model ?? undefined,
        )
        .subscribe();
    }
  }

  /** Selects finance model. */
  selectFinanceModel(
    value: string,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    const trimmed = value.trim();
    const financeModel = trimmed.length > 0 ? trimmed : null;
    mutators.setCurrentFinanceModel(financeModel);
    this.llmPreference.setRoleModel('finance', financeModel);
    const conv = state.selectedConversation();
    if (conv) {
      this.persistConversationLlmFromState(conv.id, state);
    }
  }

  /** Selects vision model. */
  selectVisionModel(
    value: string,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    const trimmed = value.trim();
    const visionModel = trimmed.length > 0 ? trimmed : null;
    mutators.setCurrentVisionModel(visionModel);
    this.llmPreference.setRoleModel('vision', visionModel);
    const conv = state.selectedConversation();
    if (conv) {
      this.persistConversationLlmFromState(conv.id, state);
    }
  }

  /** Persist panel llm to preference. */
  persistPanelLlmToPreference(state: AiChatModelSelectionState): void {
    for (const role of LLM_ROLES) {
      const provider = this.providerForRole(state, role);
      if (this.llmPreference.getRoleProvider(role) !== provider) {
        this.llmPreference.setRoleProvider(role, provider);
      }
      this.llmPreference.setRoleModel(role, this.modelForRole(state, role));
    }
  }

  /** Applies panel llm from preference. */
  applyPanelLlmFromPreference(
    mutators: Pick<
      AiChatModelSelectionMutators,
      | 'setCurrentFinanceProvider'
      | 'setCurrentChatProvider'
      | 'setCurrentVisionProvider'
      | 'setCurrentModel'
      | 'setCurrentFinanceModel'
      | 'setCurrentVisionModel'
    >,
  ): void {
    mutators.setCurrentFinanceProvider(
      this.llmPreference.getRoleProvider('finance'),
    );
    mutators.setCurrentChatProvider(this.llmPreference.getRoleProvider('chat'));
    mutators.setCurrentVisionProvider(
      this.llmPreference.getRoleProvider('vision'),
    );
    mutators.setCurrentModel(this.llmPreference.getRoleModel('chat'));
    mutators.setCurrentFinanceModel(this.llmPreference.getRoleModel('finance'));
    mutators.setCurrentVisionModel(this.llmPreference.getRoleModel('vision'));
  }

  /** Persist conversation llm selection. */
  persistConversationLlmSelection(
    convId: number,
    state: AiChatModelSelectionState,
  ): void {
    this.persistPanelLlmToPreference(state);
    this.persistConversationLlmFromState(convId, state);
  }

  /** Loads conversation llm. */
  loadConversationLlm(
    conv: Conversation,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    const stored = this.conversationFacade.loadConversationLlmFromStorage(
      conv.id,
      (value) => this.llmPreference.isProviderId(value),
    );

    let chatProvider = this.llmPreference.getRoleProvider('chat');
    if (stored.chatProvider !== null) {
      chatProvider = stored.chatProvider;
    } else if (
      conv.provider &&
      this.llmPreference.isProviderId(conv.provider)
    ) {
      chatProvider = conv.provider;
    }

    const financeProvider =
      stored.financeProvider ?? this.llmPreference.getRoleProvider('finance');
    const visionProvider =
      stored.visionProvider ?? this.llmPreference.getRoleProvider('vision');

    if (stored.chatProvider !== null) {
      mutators.setUserPinnedRoleProvider('chat', true);
    }
    if (stored.financeProvider !== null) {
      mutators.setUserPinnedRoleProvider('finance', true);
    }
    if (stored.visionProvider !== null) {
      mutators.setUserPinnedRoleProvider('vision', true);
    }

    let model: string | null = this.llmPreference.getRoleModel('chat');
    if (conv.model !== undefined) {
      model = conv.model.length > 0 ? conv.model : null;
    } else if (stored.model !== null) {
      model = stored.model;
    }

    const financeModel: string | null =
      stored.financeModel ?? this.llmPreference.getRoleModel('finance');
    const visionModel: string | null =
      stored.visionModel ?? this.llmPreference.getRoleModel('vision');

    mutators.setCurrentFinanceProvider(financeProvider);
    mutators.setCurrentChatProvider(chatProvider);
    mutators.setCurrentVisionProvider(visionProvider);
    mutators.setCurrentModel(model);
    mutators.setCurrentFinanceModel(financeModel);
    mutators.setCurrentVisionModel(visionModel);

    this.llmPreference.setRoleProvider('finance', financeProvider);
    this.llmPreference.setRoleProvider('chat', chatProvider);
    this.llmPreference.setRoleProvider('vision', visionProvider);
    this.llmPreference.setRoleModel('finance', financeModel);
    this.llmPreference.setRoleModel('chat', model);
    this.llmPreference.setRoleModel('vision', visionModel);

    for (const role of LLM_ROLES) {
      const provider =
        role === 'finance'
          ? financeProvider
          : role === 'chat'
            ? chatProvider
            : visionProvider;
      this.normalizeRoleModel(
        role,
        provider,
        this.modelOptionsForProvider(provider),
        state,
        mutators,
      );
      this.loadProviderModels(provider, false, state, mutators);
    }
  }

  /** Loads provider models. */
  loadProviderModels(
    provider: LlmProviderId,
    forceRefresh: boolean,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    if (this.isProviderLoading(provider) && !forceRefresh) {
      return;
    }
    if (forceRefresh) {
      this.bumpProviderRequestToken(provider);
    } else if (!this.isProviderLoading(provider)) {
      this.bumpProviderRequestToken(provider);
    }

    const cached = this.llmModelsService.getCachedModels(provider);
    if (cached.length > 0) {
      this.setModelsForProvider(provider, cached, true, state, mutators);
      this.setProviderFetchSource(provider, 'cache');
    } else {
      this.setModelsForProvider(provider, [], false, state, mutators);
    }

    const token = this.getProviderRequestToken(provider);
    this.setProviderLoading(provider, true);
    this.llmModelsService
      .refreshModelsWithSource(provider)
      .pipe(
        finalize(() => {
          if (token === this.getProviderRequestToken(provider)) {
            this.setProviderLoading(provider, false);
          }
        }),
      )
      .subscribe({
        next: (result) => {
          if (token !== this.getProviderRequestToken(provider)) {
            return;
          }
          if (result.source === 'error') {
            this.setProviderFetchSource(provider, 'error');
            this.llmModelsService.clearCache(provider);
            const message =
              result.error ??
              `${this.providerLabel(provider)} model list is unavailable.`;
            if (this.roleUsesProvider(state, provider)) {
              mutators.setProviderModelsError(message);
              this.setModelsForProvider(provider, [], true, state, mutators);
            }
            return;
          }
          const models = result.models;
          this.setProviderFetchSource(provider, 'api');
          this.setModelsForProvider(provider, models, true, state, mutators);
          if (this.roleUsesProvider(state, provider)) {
            mutators.setProviderModelsError(null);
            mutators.setErrorMessage(null);
            if (models.length === 0) {
              mutators.setProviderModelsError(
                `${this.providerLabel(provider)} returned an empty model list.`,
              );
            }
          }
        },
        error: () => {
          if (token !== this.getProviderRequestToken(provider)) {
            return;
          }
          this.setProviderFetchSource(provider, 'error');
          this.llmModelsService.clearCache(provider);
          const message = `${this.providerLabel(provider)} model list is unavailable.`;
          if (this.roleUsesProvider(state, provider)) {
            mutators.setProviderModelsError(message);
            this.setModelsForProvider(provider, [], true, state, mutators);
          }
        },
      });
  }

  /** Sets models for provider. */
  setModelsForProvider(
    provider: LlmProviderId,
    models: LlmModelOption[],
    normalize: boolean,
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    this.modelsByProvider.update((prev) => ({ ...prev, [provider]: models }));
    if (!normalize) {
      return;
    }
    for (const role of LLM_ROLES) {
      if (this.providerForRole(state, role) === provider) {
        this.normalizeRoleModel(role, provider, models, state, mutators);
      }
    }
  }

  /** Normalize role model. */
  normalizeRoleModel(
    role: LlmRole,
    provider: LlmProviderId,
    models: LlmModelOption[],
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    const options =
      role === 'vision' ? models.filter((m) => isVisionModel(m)) : models;
    if (options.length === 0) {
      if (role === 'vision') {
        const visionCurrent = state.currentVisionModel()?.trim() ?? '';
        if (visionCurrent.length > 0) {
          mutators.setCurrentVisionModel(null);
          this.llmPreference.setRoleModel('vision', null);
        }
      }
      return;
    }
    const ids = new Set(options.map((m) => m.id));
    const current = this.modelForRole(state, role)?.trim() ?? '';
    if (current.length > 0 && ids.has(current)) {
      return;
    }
    const recommended = options.find((m) => isModelRecommendedForRole(m, role));
    let use = recommended?.id ?? options[0].id;
    if (role === 'vision' && recommended === undefined) {
      const visionDefault = this.defaultVisionModelFor(provider);
      if (visionDefault !== null && ids.has(visionDefault)) {
        use = visionDefault;
      }
    }
    this.setModelForRole(mutators, role, use);
    this.llmPreference.setRoleModel(role, use);
  }

  /** Default vision model for. */
  defaultVisionModelFor(provider: LlmProviderId): string | null {
    const vision = this.modelOptionsForProvider(provider).filter((m) =>
      isVisionModel(m),
    );
    return vision[0]?.id ?? null;
  }

  /** Init provider models. */
  initProviderModels(
    state: AiChatModelSelectionState,
    mutators: AiChatModelSelectionMutators,
  ): void {
    const providers = new Set<LlmProviderId>([
      state.currentFinanceProvider(),
      state.currentChatProvider(),
      state.currentVisionProvider(),
    ]);
    for (const provider of providers) {
      const cached = this.llmModelsService.getCachedModels(provider);
      if (cached.length > 0) {
        this.setModelsForProvider(provider, cached, false, state, mutators);
      }
      this.loadProviderModels(provider, false, state, mutators);
    }
    this.providerAvailability.set(this.buildProviderConfiguredMap());
  }

  private isProviderLoading(provider: LlmProviderId): boolean {
    return this.loadingProviders().has(provider);
  }

  private setProviderLoading(provider: LlmProviderId, loading: boolean): void {
    this.loadingProviders.update((current) => {
      const next = new Set(current);
      if (loading) {
        next.add(provider);
      } else {
        next.delete(provider);
      }
      return next;
    });
  }

  private bumpProviderRequestToken(provider: LlmProviderId): number {
    const next = (this.modelsRequestTokenByProvider.get(provider) ?? 0) + 1;
    this.modelsRequestTokenByProvider.set(provider, next);
    return next;
  }

  private getProviderRequestToken(provider: LlmProviderId): number {
    return this.modelsRequestTokenByProvider.get(provider) ?? 0;
  }

  private setProviderFetchSource(
    provider: LlmProviderId,
    source: 'api' | 'error' | 'cache',
  ): void {
    this.providerFetchSource.update((prev) => ({
      ...prev,
      [provider]: source,
    }));
    if (this.llmPreference.getRoleProvider('chat') === provider) {
      this.providerModelsSource.set(source);
    }
  }

  private persistConversationLlmFromState(
    convId: number,
    state: AiChatModelSelectionState,
  ): void {
    const chatModel = state.selectedChatModelId();
    const financeModel = state.selectedFinanceModelId();
    const visionModel = state.selectedVisionModelId() || null;
    this.conversationFacade.saveConversationLlm(
      convId,
      state.currentChatProvider(),
      state.currentFinanceProvider(),
      state.currentVisionProvider(),
      chatModel.length > 0 ? chatModel : null,
      financeModel.length > 0 ? financeModel : null,
      visionModel,
    );
  }

  private providerForRole(
    state: AiChatModelSelectionState,
    role: LlmRole,
  ): LlmProviderId {
    switch (role) {
      case 'finance':
        return state.currentFinanceProvider();
      case 'chat':
        return state.currentChatProvider();
      case 'vision':
        return state.currentVisionProvider();
    }
  }

  private modelForRole(
    state: AiChatModelSelectionState,
    role: LlmRole,
  ): string | null {
    switch (role) {
      case 'finance':
        return state.currentFinanceModel();
      case 'chat':
        return state.currentModel();
      case 'vision':
        return state.currentVisionModel();
    }
  }

  private setProviderForRole(
    mutators: AiChatModelSelectionMutators,
    role: LlmRole,
    provider: LlmProviderId,
  ): void {
    switch (role) {
      case 'finance':
        mutators.setCurrentFinanceProvider(provider);
        break;
      case 'chat':
        mutators.setCurrentChatProvider(provider);
        break;
      case 'vision':
        mutators.setCurrentVisionProvider(provider);
        break;
    }
  }

  private setModelForRole(
    mutators: AiChatModelSelectionMutators,
    role: LlmRole,
    model: string | null,
  ): void {
    switch (role) {
      case 'finance':
        mutators.setCurrentFinanceModel(model);
        break;
      case 'chat':
        mutators.setCurrentModel(model);
        break;
      case 'vision':
        mutators.setCurrentVisionModel(model);
        break;
    }
  }

  private roleUsesProvider(
    state: AiChatModelSelectionState,
    provider: LlmProviderId,
  ): boolean {
    return LLM_ROLES.some(
      (role) => this.providerForRole(state, role) === provider,
    );
  }
}
