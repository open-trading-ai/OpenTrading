/*
 * Copyright (c) 2026 Interchouette-ITC
 * SPDX-License-Identifier: BUSL-1.1
 */
/*
 * GA4 + Consent Mode v2 for the OpenTrading sites:
 *   open-trading.ai, www.open-trading.ai  -> site_section 'site-ai'
 *   open-trading.dev                     -> site_section 'site-dev'
 *   docs.open-trading.dev                -> site_section 'docs'
 *   demo.open-trading.ai                 -> site_section 'demo'
 * Direct gtag.js (no Google Tag Manager). Consent is shared per registrable
 * domain through the cookie `ot_consent` (Domain=.open-trading.ai or
 * Domain=.open-trading.dev), which wins over the localStorage mirror
 * `ot.consent.v1` ('accepted' / 'rejected').
 * Runs only on the production hostnames above, never on localhost, the
 * desktop app, or any other host.
 */
(function () {
  'use strict';

  const GA_MEASUREMENT_ID = 'G-MB6G49HSPZ';
  const CONSENT_STORAGE_KEY = 'ot.consent.v1';
  const CONSENT_COOKIE_NAME = 'ot_consent';

  const SITES = {
    'open-trading.ai': { section: 'site-ai', domain: 'open-trading.ai' },
    'www.open-trading.ai': { section: 'site-ai', domain: 'open-trading.ai' },
    'demo.open-trading.ai': { section: 'demo', domain: 'open-trading.ai' },
    'open-trading.dev': { section: 'site-dev', domain: 'open-trading.dev' },
    'docs.open-trading.dev': { section: 'docs', domain: 'open-trading.dev' },
  };

  const hostname = String(window.location.hostname || '').toLowerCase();
  // Own properties only: inherited names such as 'constructor' must not pass the allowlist.
  const site = Object.hasOwn(SITES, hostname) ? SITES[hostname] : undefined;
  if (window.__otGaBooted || !site) {
    return;
  }
  window.__otGaBooted = true;

  const GA_SITE_SECTION = site.section;
  const GA_COOKIE_DOMAIN = site.domain;
  const CONSENT_COOKIE_DOMAIN = '.' + site.domain;
  const GTAG_SRC = 'https://www.googletagmanager.com/gtag/js?id=' + GA_MEASUREMENT_ID;

  const DENIED = {
    ad_storage: 'denied',
    analytics_storage: 'denied',
    ad_user_data: 'denied',
    ad_personalization: 'denied',
  };
  // Accepting allows analytics only; advertising stays denied.
  const ANALYTICS_GRANTED = {
    ad_storage: 'denied',
    analytics_storage: 'granted',
    ad_user_data: 'denied',
    ad_personalization: 'denied',
  };

  function readCookie() {
    const parts = String(document.cookie || '').split(';');
    let value = null;
    for (let i = 0; i < parts.length; i++) {
      const trimmed = parts[i].replace(/^\s+|\s+$/g, '');
      if (trimmed.indexOf(CONSENT_COOKIE_NAME + '=') !== 0) {
        continue;
      }
      const candidate = trimmed.slice(CONSENT_COOKIE_NAME.length + 1);
      if (candidate === 'granted' || candidate === 'denied') {
        value = candidate;
      }
    }
    return value;
  }

  function writeCookie(value) {
    // Drop a stale host-only cookie so the shared one is unambiguous.
    document.cookie = CONSENT_COOKIE_NAME + '=; Path=/; Max-Age=0; SameSite=Lax; Secure';
    document.cookie =
      CONSENT_COOKIE_NAME +
      '=' +
      value +
      '; Domain=' +
      CONSENT_COOKIE_DOMAIN +
      '; Path=/; Max-Age=31536000; SameSite=Lax; Secure';
  }

  function readLocal() {
    try {
      const raw = window.localStorage.getItem(CONSENT_STORAGE_KEY);
      if (raw === 'accepted' || raw === 'granted') {
        return 'granted';
      }
      if (raw === 'rejected' || raw === 'denied') {
        return 'denied';
      }
    } catch {
      /* storage unavailable */
    }
    return null;
  }

  function storeLocal(value) {
    try {
      window.localStorage.setItem(
        CONSENT_STORAGE_KEY,
        value === 'granted' ? 'accepted' : 'rejected'
      );
    } catch {
      /* storage unavailable */
    }
  }

  /** Cookie wins over the localStorage mirror. null = not decided yet. */
  function readChoice() {
    const cookie = readCookie();
    if (cookie) {
      storeLocal(cookie);
      return cookie;
    }
    return readLocal();
  }

  // --- gtag.js with Consent Mode v2 defaults denied, before config ---
  const hadTag = typeof window.gtag === 'function';
  window.dataLayer = window.dataLayer || [];
  if (!hadTag) {
    window.gtag = function gtag() {
      // gtag.js requires the Arguments object, not an array.
      // eslint-disable-next-line prefer-rest-params -- gtag.js requires the Arguments object
      window.dataLayer.push(arguments);
    };
    window.gtag('consent', 'default', DENIED);
  }
  if (!document.querySelector('script[src="' + GTAG_SRC + '"]')) {
    const tag = document.createElement('script');
    tag.async = true;
    tag.src = GTAG_SRC;
    (document.head || document.documentElement).appendChild(tag);
  }
  if (!hadTag) {
    window.gtag('set', { send_page_view: false });
    window.gtag('js', new Date());
    window.gtag('config', GA_MEASUREMENT_ID, {
      cookie_domain: GA_COOKIE_DOMAIN,
      send_page_view: false,
      site_section: GA_SITE_SECTION,
    });
  }

  const choice = readChoice();
  if (choice === 'granted' || choice === 'denied') {
    window.gtag('consent', 'update', choice === 'granted' ? ANALYTICS_GRANTED : DENIED);
  }

  // --- one page_view per path + query change (hash-only changes ignored) ---
  let lastPath = null;
  // Referrer of the previous view: the original document referrer, then each
  // virtual page location, so SPA navigations do not all report the landing referrer.
  let previousLocation = document.referrer;
  // The initial view waits for DOMContentLoaded: this script runs in <head>,
  // before the SPA has set the route title.
  let initialPending = document.readyState === 'loading';
  let initialView = null;
  // Views that happen before the deferred initial view is sent, kept in order.
  const queuedViews = [];
  // Title last seen on each path + query, so a deferred view keeps the title of
  // its own route even if the title has moved on before the view is sent.
  const titlesByPath = {};
  let lastTitle = document.title;
  // The landing path starts with the title served in the HTML.
  titlesByPath[currentPath()] = lastTitle;
  function rememberTitle() {
    if (document.title !== lastTitle) {
      lastTitle = document.title;
      titlesByPath[currentPath()] = lastTitle;
    }
  }
  if (typeof MutationObserver === 'function') {
    new MutationObserver(rememberTitle).observe(document, {
      subtree: true,
      childList: true,
      characterData: true,
    });
  }
  function currentPath() {
    return window.location.pathname + window.location.search;
  }
  function sendView(pagePath, pageLocation) {
    rememberTitle();
    const ownTitle = Object.hasOwn(titlesByPath, pagePath) ? titlesByPath[pagePath] : document.title;
    window.gtag('event', 'page_view', {
      page_path: pagePath,
      page_location: pageLocation,
      page_title: ownTitle,
      page_referrer: previousLocation,
      site_section: GA_SITE_SECTION,
    });
    previousLocation = pageLocation;
  }
  // Sends the deferred initial view once, then any views queued before it.
  function flushInitialView() {
    if (initialView) {
      const view = initialView;
      initialView = null;
      sendView(view.pagePath, view.pageLocation);
    }
    while (queuedViews.length) {
      const view = queuedViews.shift();
      sendView(view.pagePath, view.pageLocation);
    }
  }
  function sendPageView() {
    const path = currentPath();
    if (path === lastPath) {
      return;
    }
    lastPath = path;
    // Capture the route now: a later history change in the same task must not
    // rewrite the page_view that was scheduled for this route.
    const pagePath = path;
    const pageLocation = window.location.href;
    if (initialPending) {
      initialPending = false;
      initialView = { pagePath: pagePath, pageLocation: pageLocation };
      document.addEventListener('DOMContentLoaded', flushInitialView);
      return;
    }
    if (initialView) {
      queuedViews.push({ pagePath: pagePath, pageLocation: pageLocation });
      return;
    }
    window.setTimeout(function () {
      sendView(pagePath, pageLocation);
    }, 0);
  }
  function wrapHistory(name) {
    const original = window.history && window.history[name];
    if (typeof original !== 'function') {
      return;
    }
    window.history[name] = function (...args) {
      const result = original.apply(this, args);
      sendPageView();
      return result;
    };
  }
  wrapHistory('pushState');
  wrapHistory('replaceState');
  window.addEventListener('popstate', sendPageView);
  sendPageView();

  // --- consent banner (OpenTrading colors and fonts via the site's CSS vars) ---
  const STYLE_ID = 'ot-consent-style';
  const CSS =
    '.ot-consent{position:fixed;right:1rem;bottom:1rem;z-index:2147483000;box-sizing:border-box;' +
    'width:min(24rem,calc(100vw - 2rem));padding:1rem 1.125rem;border-radius:0.5rem;' +
    'background:var(--ot-surface,var(--app-surface-elevated,#1e222d));' +
    'color:var(--ot-text,var(--app-text,#f2f1ed));' +
    'border:1px solid var(--ot-border,var(--app-border-input,#363a45));' +
    'box-shadow:0 8px 28px rgba(0,0,0,.35);' +
    "font-family:var(--ot-font-body,'IBM Plex Sans',system-ui,sans-serif);font-size:.875rem;line-height:1.5;text-align:left}" +
    '.ot-consent *{box-sizing:border-box}' +
    '.ot-consent__title{margin:0 0 .25rem;font-weight:600;font-size:.9375rem}' +
    '.ot-consent__text{margin:0 0 .875rem;color:var(--ot-text-muted,var(--app-text,#c7cbd4))}' +
    '.ot-consent__actions{display:flex;justify-content:flex-end;gap:.5rem}' +
    '.ot-consent__btn{font:inherit;font-weight:500;cursor:pointer;padding:.4rem .95rem;border-radius:0.375rem;' +
    'border:1px solid var(--ot-border,var(--app-border-input,#363a45));background:transparent;color:inherit}' +
    '.ot-consent__btn:hover{background:var(--ot-surface-elevated,var(--app-surface-hover,#2a2e39))}' +
    '.ot-consent__btn--primary{background:var(--ot-primary,#f2f1ed);border-color:var(--ot-primary,#f2f1ed);' +
    'color:var(--ot-on-primary,#111316)}' +
    '.ot-consent__btn--primary:hover{background:var(--ot-primary-hover,#ffffff)}' +
    '.ot-consent__btn:focus-visible{outline:2px solid currentColor;outline-offset:2px}' +
    '@media (max-width:30rem){.ot-consent{right:.5rem;bottom:.5rem;width:calc(100vw - 1rem)}}';

  function removeBanner() {
    const existing = document.querySelector('[data-ot-consent]');
    if (existing && existing.parentNode) {
      existing.parentNode.removeChild(existing);
    }
  }

  function decide(value) {
    storeLocal(value);
    writeCookie(value);
    window.gtag('consent', 'update', value === 'granted' ? ANALYTICS_GRANTED : DENIED);
    removeBanner();
  }

  function button(label, primary, value) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'ot-consent__btn' + (primary ? ' ot-consent__btn--primary' : '');
    b.textContent = label;
    b.addEventListener('click', function () {
      decide(value);
    });
    return b;
  }

  function showBanner() {
    if (!document.body || document.querySelector('[data-ot-consent]')) {
      return;
    }
    if (!document.getElementById(STYLE_ID)) {
      const style = document.createElement('style');
      style.id = STYLE_ID;
      style.textContent = CSS;
      (document.head || document.documentElement).appendChild(style);
    }
    const box = document.createElement('aside');
    box.className = 'ot-consent';
    box.setAttribute('data-ot-consent', '');
    box.setAttribute('role', 'dialog');
    box.setAttribute('aria-modal', 'false');
    box.setAttribute('aria-labelledby', 'ot-consent-title');
    box.setAttribute('aria-describedby', 'ot-consent-text');

    const title = document.createElement('p');
    title.className = 'ot-consent__title';
    title.id = 'ot-consent-title';
    title.textContent = 'Analytics cookies';

    const text = document.createElement('p');
    text.className = 'ot-consent__text';
    text.id = 'ot-consent-text';
    text.textContent =
      'We use analytics cookies only if you accept. Declining keeps analytics storage off.';

    const actions = document.createElement('div');
    actions.className = 'ot-consent__actions';
    actions.appendChild(button('Decline', false, 'denied'));
    actions.appendChild(button('Accept', true, 'granted'));

    box.appendChild(title);
    box.appendChild(text);
    box.appendChild(actions);
    document.body.appendChild(box);
  }

  function maybeBanner() {
    // Re-read: another tab on the same domain may have decided meanwhile.
    const current = readChoice();
    if (current === null) {
      showBanner();
    } else {
      // Apply the re-read choice: another tab may have changed it since the load-time read.
      window.gtag('consent', 'update', current === 'granted' ? ANALYTICS_GRANTED : DENIED);
      removeBanner();
    }
  }

  // Lets a privacy page reopen the choice: window.otConsent.open().
  window.otConsent = {
    open: function () {
      if (document.body) {
        showBanner();
      }
    },
    choice: readChoice,
  };

  if (document.body) {
    maybeBanner();
  } else {
    document.addEventListener('DOMContentLoaded', maybeBanner);
  }
})();
