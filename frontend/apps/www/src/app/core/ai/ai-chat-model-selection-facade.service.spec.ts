// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

import { TestBed } from '@angular/core/testing';
import {
  HttpClientTestingModule,
  HttpTestingController,
} from '@angular/common/http/testing';
import {
  AiChatModelSelectionFacadeService,
  type AiChatModelSelectionMutators,
  type AiChatModelSelectionState,
} from './ai-chat-model-selection-facade.service';
import { LlmModelsService } from './llm-models.service';
import { LlmCredentialsService } from './llm-credentials.service';
import { LlmPreferenceService } from './llm-preference.service';
import { LlmChatService } from './llm-chat.service';
import { ConversationService } from './conversation.service';
import { AiChatConversationFacadeService } from './ai-chat-conversation-facade.service';
import { LocalStorageService } from '../shell/local-storage.service';
import type { LlmProviderId } from '../constants/llm-providers.constants';

describe('AiChatModelSelectionFacadeService', () => {
  let facade: AiChatModelSelectionFacadeService;
  let httpMock: HttpTestingController;
  let storage: Map<string, unknown>;

  let financeProvider: LlmProviderId = 'zai';
  let chatProvider: LlmProviderId = 'zai';
  let visionProvider: LlmProviderId = 'zai';
  let providerModelsError: string | null = null;

  const mutators: AiChatModelSelectionMutators = {
    setCurrentFinanceProvider: (value) => {
      financeProvider = value;
    },
    setCurrentChatProvider: (value) => {
      chatProvider = value;
    },
    setCurrentVisionProvider: (value) => {
      visionProvider = value;
    },
    setCurrentModel: () => undefined,
    setCurrentFinanceModel: () => undefined,
    setCurrentVisionModel: () => undefined,
    setErrorMessage: () => undefined,
    setProviderModelsError: (value) => {
      providerModelsError = value;
    },
    setUserPinnedRoleProvider: () => undefined,
    updateConversations: (updater) => updater([]),
    setSelectedConversation: () => undefined,
  };

  function selectionState(): AiChatModelSelectionState {
    return {
      currentFinanceProvider: () => financeProvider,
      currentChatProvider: () => chatProvider,
      currentVisionProvider: () => visionProvider,
      currentModel: () => null,
      currentFinanceModel: () => null,
      currentVisionModel: () => null,
      selectedChatModelId: () => '',
      selectedFinanceModelId: () => '',
      selectedVisionModelId: () => '',
      selectedConversation: () => null,
      modelsLoading: () => facade.modelsLoading(),
      userPinnedRoleProviders: () => ({}),
    };
  }

  beforeEach(() => {
    storage = new Map();
    financeProvider = 'zai';
    chatProvider = 'zai';
    visionProvider = 'zai';
    providerModelsError = null;

    TestBed.configureTestingModule({
      imports: [HttpClientTestingModule],
      providers: [
        AiChatModelSelectionFacadeService,
        LlmModelsService,
        {
          provide: LlmCredentialsService,
          useValue: {
            getRequestCredentials: () => ({}),
            hasProviderKey: () => false,
          },
        },
        {
          provide: LlmPreferenceService,
          useValue: {
            getRoleProvider: (role: string) => {
              if (role === 'finance') return financeProvider;
              if (role === 'chat') return chatProvider;
              return visionProvider;
            },
            setRoleProvider: () => undefined,
            setRoleModel: () => undefined,
            getModelForRoleProvider: () => null,
          },
        },
        {
          provide: LlmChatService,
          useValue: {
            getProvidersWithCredentials: () => ({
              subscribe: (handlers: {
                next?: (value: {
                  providers: { id: string; available: boolean }[];
                }) => void;
              }) => {
                handlers.next?.({
                  providers: [
                    { id: 'zai', available: true },
                    { id: 'groq', available: true },
                  ],
                });
                return { unsubscribe: () => undefined };
              },
            }),
            getIllustrationStatus: () => ({
              subscribe: (handlers: { next?: () => void }) => {
                handlers.next?.();
                return { unsubscribe: () => undefined };
              },
            }),
          },
        },
        {
          provide: ConversationService,
          useValue: {},
        },
        {
          provide: AiChatConversationFacadeService,
          useValue: {},
        },
        {
          provide: LocalStorageService,
          useValue: {
            get: (key: string) => storage.get(key) ?? null,
            set: (key: string, value: unknown) => {
              storage.set(key, value);
            },
            remove: (key: string) => {
              storage.delete(key);
            },
          },
        },
      ],
    });

    facade = TestBed.inject(AiChatModelSelectionFacadeService);
    httpMock = TestBed.inject(HttpTestingController);
  });

  afterEach(() => {
    httpMock.verify();
  });

  it('loads different providers in parallel without blocking', () => {
    financeProvider = 'zai';
    chatProvider = 'groq';
    visionProvider = 'zai';

    facade.loadProviderModels('zai', false, selectionState(), mutators);
    facade.loadProviderModels('groq', false, selectionState(), mutators);

    const zaiReq = httpMock.expectOne('/trading/llm/zai/models');
    const groqReq = httpMock.expectOne('/trading/llm/groq/models');
    expect(zaiReq.request.method).toBe('POST');
    expect(groqReq.request.method).toBe('POST');

    zaiReq.flush({
      source: 'api',
      models: [{ id: 'gpt-4.1-mini', label: 'gpt-4.1-mini' }],
    });
    groqReq.flush({
      source: 'api',
      models: [{ id: 'llama-3.3-70b', label: 'llama-3.3-70b' }],
    });

    expect(facade.modelOptionsForProvider('zai').map((m) => m.id)).toEqual([
      'gpt-4.1-mini',
    ]);
    expect(facade.modelOptionsForProvider('groq').map((m) => m.id)).toEqual([
      'llama-3.3-70b',
    ]);
  });

  it('reports error when model fetch fails without scheduling another request', () => {
    facade.loadProviderModels('zai', false, selectionState(), mutators);

    const req = httpMock.expectOne('/trading/llm/zai/models');
    req.flush({
      source: 'error',
      models: [],
      error: 'temporary failure',
    });

    expect(facade.modelOptionsForProvider('zai')).toEqual([]);
    expect(providerModelsError).toBe('temporary failure');
    httpMock.expectNone('/trading/llm/zai/models');
  });

  it('reloads models when provider availability refresh finds an empty list', () => {
    facade.loadProviderModels('zai', false, selectionState(), mutators);
    const failed = httpMock.expectOne('/trading/llm/zai/models');
    failed.flush({
      source: 'error',
      models: [],
      error: 'temporary failure',
    });

    facade.refreshProviderAvailability(selectionState(), mutators);

    const reload = httpMock.expectOne('/trading/llm/zai/models');
    reload.flush({
      source: 'api',
      models: [{ id: 'gpt-4.1-mini', label: 'gpt-4.1-mini' }],
    });

    expect(facade.modelOptionsForProvider('zai').map((m) => m.id)).toEqual([
      'gpt-4.1-mini',
    ]);
    expect(providerModelsError).toBeNull();
  });

  it('loads models when provider changes', () => {
    facade.loadProviderModels('zai', false, selectionState(), mutators);
    const zaiReq = httpMock.expectOne('/trading/llm/zai/models');
    zaiReq.flush({
      source: 'error',
      models: [],
      error: 'temporary failure',
    });

    chatProvider = 'groq';
    facade.selectChatProvider('groq', selectionState(), mutators);

    const groqReq = httpMock.expectOne('/trading/llm/groq/models');
    groqReq.flush({
      source: 'api',
      models: [{ id: 'llama-3.3-70b', label: 'llama-3.3-70b' }],
    });

    expect(facade.modelOptionsForProvider('groq').map((m) => m.id)).toEqual([
      'llama-3.3-70b',
    ]);
    httpMock.expectNone('/trading/llm/zai/models');
  });
});
