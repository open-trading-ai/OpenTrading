// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

import { HttpClient } from '@angular/common/http';
import { Injectable, inject, signal } from '@angular/core';
import { firstValueFrom } from 'rxjs';
import type {
  SupportDirectSupportOption,
  SupportLinksConfig,
} from '../types/support-links.types';

const SUPPORT_LINKS_ASSET = 'assets/support-links.json';

const DIRECT_SUPPORT_LABELS: Record<SupportDirectSupportOption['id'], string> =
  {
    buyMeACoffee: 'Buy Me a Coffee',
    paypal: 'PayPal',
    revolut: 'Revolut',
    kucoinPay: 'KuCoin Pay',
  };

function hasUrl(value: string): boolean {
  return value.trim().length > 0;
}

/** Resolves and opens support/docs links. */
@Injectable({
  providedIn: 'root',
})
export class SupportLinksService {
  private readonly http = inject(HttpClient);
  private readonly configSignal = signal<SupportLinksConfig | null>(null);
  private loadPromise: Promise<SupportLinksConfig> | null = null;

  readonly config = this.configSignal.asReadonly();

  /** Loads support link config from bundled assets (cached after first load). */
  async ensureLoaded(): Promise<SupportLinksConfig> {
    const cached = this.configSignal();
    if (cached) {
      return cached;
    }
    if (!this.loadPromise) {
      this.loadPromise = firstValueFrom(
        this.http.get<SupportLinksConfig>(SUPPORT_LINKS_ASSET),
      ).then((config) => {
        this.configSignal.set(config);
        return config;
      });
    }
    return this.loadPromise;
  }

  /** Direct support options. */
  directSupportOptions(
    config: SupportLinksConfig,
  ): SupportDirectSupportOption[] {
    return (
      Object.entries(config.directSupport) as [
        SupportDirectSupportOption['id'],
        string,
      ][]
    )
      .filter(([, url]) => hasUrl(url))
      .map(([id, url]) => ({
        id,
        label: DIRECT_SUPPORT_LABELS[id],
        url: url.trim(),
      }));
  }

  /** Whether has direct support. */
  hasDirectSupport(config: SupportLinksConfig): boolean {
    return this.directSupportOptions(config).length > 0;
  }

  /** Whether has three commas partner. */
  hasThreeCommasPartner(config: SupportLinksConfig): boolean {
    const partner = config.partners.threeCommas;
    return hasUrl(partner.url) && hasUrl(partner.imageUrl);
  }

  /** Whether has ku coin referral partner. */
  hasKuCoinReferralPartner(config: SupportLinksConfig): boolean {
    return hasUrl(config.partners.kucoinReferral.url);
  }

  /** Whether has partners. */
  hasPartners(config: SupportLinksConfig): boolean {
    return (
      this.hasThreeCommasPartner(config) ||
      this.hasKuCoinReferralPartner(config)
    );
  }

  /** Show git hub sponsors link. */
  showGitHubSponsorsLink(config: SupportLinksConfig): boolean {
    return config.githubSponsors.enabled && hasUrl(config.githubSponsors.url);
  }

  /** Whether the GitHub Sponsors block has a link or status message to show. */
  showGitHubSponsorsSection(config: SupportLinksConfig): boolean {
    return (
      this.showGitHubSponsorsLink(config) ||
      (!config.githubSponsors.enabled &&
        hasUrl(config.githubSponsors.statusMessage))
    );
  }

  /** Whether is menu visible. */
  isMenuVisible(config: SupportLinksConfig): boolean {
    if (!config.inApp?.menuVisible) {
      return false;
    }
    return (
      this.hasDirectSupport(config) ||
      this.hasPartners(config) ||
      hasUrl(config.partnershipEmail) ||
      this.showGitHubSponsorsSection(config)
    );
  }
}
