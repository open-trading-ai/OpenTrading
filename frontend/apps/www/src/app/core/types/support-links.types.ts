// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

export interface SupportLinksThreeCommasPartner {
  url: string;
  imageUrl: string;
  imageAlt: string;
}

export interface SupportLinksKuCoinReferralPartner {
  url: string;
  label: string;
}

export interface SupportLinksPartners {
  threeCommas: SupportLinksThreeCommasPartner;
  kucoinReferral: SupportLinksKuCoinReferralPartner;
}

export interface SupportLinksDirectSupport {
  buyMeACoffee: string;
  paypal: string;
  revolut: string;
  kucoinPay: string;
}

export interface SupportLinksGitHubSponsors {
  enabled: boolean;
  url: string;
  statusMessage: string;
}

export interface SupportLinksInApp {
  menuVisible: boolean;
}

export interface SupportLinksConfig {
  inApp: SupportLinksInApp;
  partnershipEmail: string;
  directSupport: SupportLinksDirectSupport;
  githubSponsors: SupportLinksGitHubSponsors;
  partners: SupportLinksPartners;
}

export interface SupportDirectSupportOption {
  id: 'buyMeACoffee' | 'paypal' | 'revolut' | 'kucoinPay';
  label: string;
  url: string;
}
