// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

import { TestBed } from '@angular/core/testing';
import {
  HttpClientTestingModule,
  HttpTestingController,
} from '@angular/common/http/testing';
import { LlmModelsService } from './llm-models.service';
import { LlmCredentialsService } from './llm-credentials.service';
import { LocalStorageService } from '../shell/local-storage.service';
import { LLM_PROVIDER_IDS } from '../constants/llm-providers.constants';

describe('LlmModelsService', () => {
  let service: LlmModelsService;
  let httpMock: HttpTestingController;
  let storage: Map<string, unknown>;

  beforeEach(() => {
    storage = new Map();
    TestBed.configureTestingModule({
      imports: [HttpClientTestingModule],
      providers: [
        LlmModelsService,
        {
          provide: LlmCredentialsService,
          useValue: {
            getRequestCredentials: () => ({}),
          },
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

    service = TestBed.inject(LlmModelsService);
    httpMock = TestBed.inject(HttpTestingController);
  });

  afterEach(() => {
    httpMock.verify();
  });

  it('uses provider models endpoint for ollama', () => {
    let models: string[] = [];

    service.refreshModels('ollama').subscribe((res) => {
      models = res.map((m) => m.id);
    });

    const req = httpMock.expectOne('/trading/llm/ollama/models');
    expect(req.request.method).toBe('POST');
    req.flush({
      source: 'api',
      models: [{ id: 'qwen2.5:3b', label: 'qwen2.5:3b' }],
    });

    expect(models).toContain('qwen2.5:3b');
  });

  it('returns api source when provider responds with live models', () => {
    let responseSource = '';
    let responseModels: string[] = [];

    service.refreshModelsWithSource('zai').subscribe((res) => {
      responseSource = res.source;
      responseModels = res.models.map((m) => m.id);
    });

    const req = httpMock.expectOne('/trading/llm/zai/models');
    expect(req.request.method).toBe('POST');
    req.flush({
      source: 'api',
      models: [{ id: 'gpt-4.1-mini', label: 'gpt-4.1-mini' }],
    });

    expect(responseSource).toBe('api');
    expect(responseModels).toContain('gpt-4.1-mini');
  });

  it.each(LLM_PROVIDER_IDS)(
    'clears v6 cache when provider %s returns error',
    (provider) => {
      storage.set(`tp_llm_models_v6_${provider}`, [
        { id: 'stale-model', label: 'stale-model' },
      ]);

      let responseSource = '';
      service.refreshModelsWithSource(provider).subscribe((res) => {
        responseSource = res.source;
      });

      const req = httpMock.expectOne(`/trading/llm/${provider}/models`);
      req.flush({
        source: 'error',
        models: [],
        error: 'Provider is not configured.',
      });

      expect(responseSource).toBe('error');
      expect(storage.has(`tp_llm_models_v6_${provider}`)).toBe(false);
      expect(service.getCachedModels(provider)).toEqual([]);
    },
  );

  it('returns error source on HTTP failure and clears cache', () => {
    storage.set('tp_llm_models_v6_groq', [
      { id: 'stale-model', label: 'stale-model' },
    ]);

    let responseSource = '';
    let responseModelsCount = 0;

    service.refreshModelsWithSource('groq').subscribe((res) => {
      responseSource = res.source;
      responseModelsCount = res.models.length;
    });

    const req = httpMock.expectOne('/trading/llm/groq/models');
    req.error(new ErrorEvent('NetworkError'));

    expect(responseSource).toBe('error');
    expect(responseModelsCount).toBe(0);
    expect(storage.has('tp_llm_models_v6_groq')).toBe(false);
  });

  it('dedupes without duplicates', () => {
    const deduped = service.dedupeModels([
      { id: 'a', label: 'A' },
      { id: 'b', label: 'B' },
      { id: 'b', label: 'B2' },
      { id: 'c', label: 'C' },
    ]);
    expect(deduped.map((m) => m.id)).toEqual(['a', 'b', 'c']);
  });
});
