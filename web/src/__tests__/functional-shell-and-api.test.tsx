// OctopAI v2.0.0 — Functional tests: whole-app flows and the API client contract
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { api, clearCsrfToken, setCsrfToken } from '../lib/api';
import type { UserProfile } from '../lib/types';
import {
  FakeEventSource,
  installFetchStub,
  jsonResponse,
  makeTestArms,
  TEST_QUORUM,
  TEST_STATUS,
  TEST_USER,
  type FetchHandler,
} from './helpers';

const EMPTY_LEDGER = {
  accounts: [],
  entries: [],
  mandates: [],
  escrows: [],
  invariant: {
    balanced: true,
    chain_valid: true,
    total_debits_ukex: '0',
    total_credits_ukex: '0',
    entries_count: 0,
    head_hash: 'h',
  },
};

/** Stubs the endpoints the signed-in shell reads; `extra` runs first and may answer or pass. */
function installAppStub(user: UserProfile, extra?: (url: string, init?: RequestInit) => Response | undefined) {
  const handler: FetchHandler = (url, init) => {
    const custom = extra?.(url, init);
    if (custom) return custom;
    if (url === '/api/v1/status') return jsonResponse(TEST_STATUS);
    if (url === '/api/v1/auth/me') return jsonResponse({ authenticated: true, setup_required: false, user });
    if (url === '/api/v1/arms') return jsonResponse({ arms: makeTestArms(), quorum: TEST_QUORUM });
    if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [], total: 0 });
    if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
    if (url === '/api/v1/ledger/overview') return jsonResponse(EMPTY_LEDGER);
    return jsonResponse({});
  };
  return installFetchStub(handler);
}

describe('functional: Studio shell flows', () => {
  beforeEach(() => {
    clearCsrfToken();
    FakeEventSource.instances = [];
    vi.stubGlobal('EventSource', FakeEventSource);
  });

  it('offers a skip link that moves focus to the main content', async () => {
    installAppStub(TEST_USER);
    render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();

    const skip = screen.getByRole('link', { name: 'Skip to main content' });
    // It is the first thing a keyboard user reaches.
    await userEvent.tab();
    expect(document.activeElement).toBe(skip);
    const main = screen.getByRole('main');
    expect(skip.getAttribute('href')).toBe(`#${main.id}`);
    await userEvent.keyboard('{Enter}');
    expect(document.activeElement).toBe(main);
  });

  it('treats the mobile navigation as a modal: focus moves in, stays in, and returns on Escape', async () => {
    installAppStub(TEST_USER);
    render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();

    const opener = screen.getByRole('button', { name: 'Open navigation' });
    await userEvent.click(opener);
    const dialog = screen.getByRole('dialog', { name: 'Navigation menu' });
    expect(dialog.contains(document.activeElement)).toBe(true);

    // Shift+Tab from the first control wraps to the last one inside the menu, not to the page.
    await userEvent.tab({ shift: true });
    expect(dialog.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).toBe(within(dialog).getByRole('button', { name: 'User menu' }));
    await userEvent.tab();
    expect(dialog.contains(document.activeElement)).toBe(true);

    // Number shortcuts are ignored while the menu is open.
    fireEvent.keyDown(window, { key: '5' });
    expect(screen.getByRole('heading', { level: 1, name: 'Fabric' })).toBeTruthy();

    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Navigation menu' })).toBeNull());
    expect(document.activeElement).toBe(opener);
  });

  it('closes only the command palette on Escape when the mobile navigation is open behind it', async () => {
    installAppStub(TEST_USER);
    render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Open navigation' }));
    expect(screen.getByRole('dialog', { name: 'Navigation menu' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(await screen.findByRole('dialog', { name: 'Quick command palette' })).toBeTruthy();

    // First Escape closes the palette on top; the navigation behind it stays open.
    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Quick command palette' })).toBeNull());
    expect(screen.getByRole('dialog', { name: 'Navigation menu' })).toBeTruthy();

    // Second Escape closes the navigation.
    fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Navigation menu' })).toBeNull());
  });

  it('does not leave the user menu open after the mobile navigation is closed with its Close button', async () => {
    installAppStub(TEST_USER);
    render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Open navigation' }));
    const first = within(screen.getByRole('dialog', { name: 'Navigation menu' }));
    await userEvent.click(first.getByRole('button', { name: 'User menu' }));
    expect(first.getByRole('button', { name: 'Account & settings' })).toBeTruthy();
    await userEvent.click(first.getByRole('button', { name: 'Close navigation' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Navigation menu' })).toBeNull());
    expect(screen.queryByRole('button', { name: 'Account & settings' })).toBeNull();

    await userEvent.click(screen.getByRole('button', { name: 'Open navigation' }));
    const second = within(screen.getByRole('dialog', { name: 'Navigation menu' }));
    expect(second.queryByRole('button', { name: 'Account & settings' })).toBeNull();
    expect(second.getByRole('button', { name: 'User menu' }).getAttribute('aria-expanded')).toBe('false');
  });

  it('closes the mobile navigation when Account & settings is chosen from it', async () => {
    installAppStub(TEST_USER);
    render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Open navigation' }));
    const dialog = within(screen.getByRole('dialog', { name: 'Navigation menu' }));
    await userEvent.click(dialog.getByRole('button', { name: 'User menu' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Account & settings' }));

    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Navigation menu' })).toBeNull());
    expect(screen.getByRole('heading', { level: 1, name: 'Settings' })).toBeTruthy();
    expect(await screen.findByRole('tab', { name: 'Providers' })).toBeTruthy();
  });

  it('returns to sign-in with one clear notice when the session has expired', async () => {
    let expired = false;
    installAppStub(TEST_USER, (url) => {
      if (expired && (url === '/api/v1/memory' || url === '/api/v1/arms' || url === '/api/v1/status')) {
        return jsonResponse({ error: { code: 'unauthorized', message: 'Sign in required.' } }, 401);
      }
      return undefined;
    });
    render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();

    expired = true;
    // Open Memory (one 401) and refresh status and arms (one more 401) at the same time.
    fireEvent.keyDown(window, { key: '5' });
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    await userEvent.click(await screen.findByText('Refresh live node status'));

    expect(await screen.findByRole('heading', { name: 'Welcome back' })).toBeTruthy();
    const notices = await screen.findAllByText('Session expired');
    expect(notices.length).toBe(1);
    expect(screen.getByText('Sign in again to continue.')).toBeTruthy();
    // The live stream is closed once the session is gone.
    expect(FakeEventSource.instances.every((es) => es.closed)).toBe(true);
  });

  it('explains provider limits to a user who signed in to their own workspace', async () => {
    const tenant: UserProfile = {
      ...TEST_USER,
      id: 'usr-9',
      username: 'zed',
      display_name: 'Zed',
      role: 'operator',
      workspace_id: 'ws_91c2',
      wallet_id: 'acct:user-zed',
    };
    installAppStub(tenant);
    render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();

    fireEvent.keyDown(window, { key: '2' });
    const select = await screen.findByLabelText('Model provider (optional)');
    expect(within(select).getByRole('option', { name: 'Built-in local kernel' })).toBeTruthy();
    expect(screen.getByText(/Tasks from your workspace run on the built-in local kernel/)).toBeTruthy();
    // The sidebar shows the live version reported by the node.
    expect(screen.getAllByText(new RegExp(`^v${TEST_STATUS.version.replace(/\./g, '\\.')} · `)).length).toBeGreaterThan(0);
  });
});

describe('functional: API client contract for arm briefs, models, prices, calls, and review stats', () => {
  it('calls the documented routes with the right method, encoding, body, and CSRF header', async () => {
    setCsrfToken('c'.repeat(64));
    const calls: Array<{ url: string; method: string; body: unknown; csrf: string | null }> = [];
    const spy = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      calls.push({
        url: String(input),
        method: init?.method ?? 'GET',
        body: typeof init?.body === 'string' ? JSON.parse(init.body) : null,
        csrf: headers.get('X-CSRF-Token'),
      });
      if (String(input) === '/api/v1/reviews/stats') {
        return jsonResponse({
          reviewers: [
            {
              reviewer_arm_id: 'arm-kuro',
              reviewer_arm_name: 'Kuro',
              reviews: 22,
              approve: 0,
              reject: 20,
              abstain: 2,
              reject_rate: 1,
              same_model_as_executor: 0,
              never_rejects: false,
              always_rejects: true,
            },
          ],
          never_rejects_threshold: 20,
          always_rejects_threshold: 20,
          note: 'Reviewers are flagged after 20 decided verdicts.',
        });
      }
      return jsonResponse({ ok: true, prices: [], model_calls: [], reviewers: [] });
    });
    vi.stubGlobal('fetch', spy);

    await api.getArmBrief('arm coral/1');
    await api.setArmBrief('arm-coral', { purpose: 'Reason', refuse: 'Payments', good_result: 'Cited answer' });
    await api.setArmModel('arm-coral', { provider_id: null });
    await api.setArmModel('arm-coral', { provider_id: 'prov-1', model: 'llama3.2' });
    await api.listModelPrices();
    await api.addModelPrice({ model: 'llama3.2', provider_kind: 'openai_compat', input_usd_per_mtok: 0.5, output_usd_per_mtok: 1.5 });
    await api.listModelCalls();
    await api.listModelCalls({ task_id: 'task 1&x', limit: 5 });
    const reviewStats = await api.getReviewStats();
    expect(reviewStats.never_rejects_threshold).toBe(20);
    expect(reviewStats.always_rejects_threshold).toBe(20);
    expect(reviewStats.note).toBe('Reviewers are flagged after 20 decided verdicts.');
    expect(reviewStats.reviewers[0].never_rejects).toBe(false);
    expect(reviewStats.reviewers[0].always_rejects).toBe(true);

    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      'GET /api/v1/arms/arm%20coral%2F1/brief',
      'POST /api/v1/arms/arm-coral/brief',
      'POST /api/v1/arms/arm-coral/model',
      'POST /api/v1/arms/arm-coral/model',
      'GET /api/v1/model-prices',
      'POST /api/v1/model-prices',
      'GET /api/v1/model-calls',
      'GET /api/v1/model-calls?task_id=task+1%26x&limit=5',
      'GET /api/v1/reviews/stats',
    ]);
    expect(calls[1].body).toEqual({ purpose: 'Reason', refuse: 'Payments', good_result: 'Cited answer' });
    expect(calls[2].body).toEqual({ provider_id: null });
    expect(calls[3].body).toEqual({ provider_id: 'prov-1', model: 'llama3.2' });
    expect(calls[5].body).toEqual({
      model: 'llama3.2',
      provider_kind: 'openai_compat',
      input_usd_per_mtok: 0.5,
      output_usd_per_mtok: 1.5,
    });
    // Every write carries the CSRF token; reads do not send one.
    for (const c of calls) {
      expect(c.csrf).toBe(c.method === 'POST' ? 'c'.repeat(64) : null);
    }
  });
});
