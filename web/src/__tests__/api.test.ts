import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  api,
  ApiError,
  buildVoiceWsUrl,
  clearCsrfToken,
  ensureCsrfToken,
  errorMessage,
  getCachedCsrfToken,
  MCP_PROTOCOL_VERSION,
  setCsrfToken,
  setUnauthorizedHandler,
} from '../lib/api';
import { jsonResponse, TEST_STATUS, TEST_USER } from './helpers';

describe('api client', () => {
  beforeEach(() => {
    clearCsrfToken();
    setUnauthorizedHandler(null);
  });

  it('fetches, caches, deduplicates, and clears CSRF token strictly in memory', async () => {
    const spy = vi.fn().mockResolvedValue(jsonResponse({ csrf_token: 'tok-1' }));
    vi.stubGlobal('fetch', spy);

    const [a, b] = await Promise.all([ensureCsrfToken(), ensureCsrfToken()]);
    expect(a).toBe('tok-1');
    expect(b).toBe('tok-1');
    expect(spy).toHaveBeenCalledTimes(1);
    expect(getCachedCsrfToken()).toBe('tok-1');
    expect(window.localStorage.length).toBe(0);

    // Concurrent forceRefresh calls are also deduplicated
    const spy2 = vi.fn().mockResolvedValue(jsonResponse({ csrf_token: 'tok-2' }));
    vi.stubGlobal('fetch', spy2);
    const [c, d] = await Promise.all([ensureCsrfToken(true), ensureCsrfToken(true)]);
    expect(c).toBe('tok-2');
    expect(d).toBe('tok-2');
    expect(spy2).toHaveBeenCalledTimes(1);

    clearCsrfToken();
    expect(getCachedCsrfToken()).toBeNull();
  });

  it('throws on missing or failed CSRF fetch', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValueOnce(jsonResponse({}, 200)));
    await expect(ensureCsrfToken(true)).rejects.toThrow('empty CSRF');

    vi.stubGlobal('fetch', vi.fn().mockResolvedValueOnce(jsonResponse({ error: { code: 'internal_error', message: 'boom' } }, 500)));
    await expect(ensureCsrfToken(true)).rejects.toThrow('boom');
  });

  it('retries POST once on csrf_failed and rotates token on login/setup/register', async () => {
    setCsrfToken('stale');
    const spy = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse({ error: { code: 'csrf_failed', message: 'bad csrf' } }, 403))
      .mockResolvedValueOnce(jsonResponse({ csrf_token: 'fresh' }))
      .mockResolvedValueOnce(jsonResponse({ user: TEST_USER, csrf_token: 'rotated' }));
    vi.stubGlobal('fetch', spy);

    const res = await api.login({ username: 'ash', password: 'StrongPassword123!' });
    expect(res.user.username).toBe('ash');
    expect(getCachedCsrfToken()).toBe('rotated');

    // Setup without returned csrf_token triggers refresh
    const spy2 = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse({ user: TEST_USER }))
      .mockResolvedValueOnce(jsonResponse({ csrf_token: 'after-setup' }))
      .mockResolvedValueOnce(jsonResponse({ user: TEST_USER }))
      .mockResolvedValueOnce(jsonResponse({ csrf_token: 'after-reg' }))
      .mockResolvedValueOnce(jsonResponse({ user: TEST_USER, csrf_token: 'reg-rot' }))
      .mockResolvedValueOnce(jsonResponse({ user: TEST_USER, csrf_token: 'setup-rot' }))
      .mockResolvedValueOnce(jsonResponse({ user: TEST_USER }))
      .mockResolvedValueOnce(jsonResponse({ csrf_token: 'after-login' }))
      .mockResolvedValueOnce(jsonResponse({ ok: true }));
    vi.stubGlobal('fetch', spy2);

    await api.setup({ username: 'ash', display_name: 'Ash', password: 'StrongPassword123!' });
    expect(getCachedCsrfToken()).toBe('after-setup');
    await api.register({ username: 'bob', display_name: 'Bob', password: 'StrongPassword123!' });
    expect(getCachedCsrfToken()).toBe('after-reg');
    await api.register({ username: 'bob2', display_name: 'Bob2', password: 'StrongPassword123!' });
    expect(getCachedCsrfToken()).toBe('reg-rot');
    await api.setup({ username: 'ash2', display_name: 'Ash2', password: 'StrongPassword123!' });
    expect(getCachedCsrfToken()).toBe('setup-rot');
    await api.login({ username: 'ash', password: 'StrongPassword123!' });
    expect(getCachedCsrfToken()).toBe('after-login');
    await api.logout();
    expect(getCachedCsrfToken()).toBeNull();
  });

  it('invokes unauthorized handler on 401 for non-auth endpoints and /api/v1/auth/api-keys, not login', async () => {
    const onUnauth = vi.fn();
    setUnauthorizedHandler(onUnauth);
    setCsrfToken('tok');
    vi.stubGlobal(
      'fetch',
      vi
        .fn()
        .mockResolvedValueOnce(new Response('plain text error', { status: 401 }))
        .mockResolvedValueOnce(jsonResponse({ error: { code: 'unauthorized', message: 'expired' } }, 401))
        .mockResolvedValueOnce(jsonResponse({ error: { code: 'unauthorized', message: 'expired key list' } }, 401))
        .mockResolvedValueOnce(jsonResponse({ error: { code: 'unauthorized', message: 'bad pass' } }, 401)),
    );
    await expect(api.getArms()).rejects.toBeInstanceOf(ApiError);
    await expect(api.publishMesh({ key_expr: 'octopai/x', payload: {} })).rejects.toThrow('expired');
    await expect(api.listApiKeys()).rejects.toThrow('expired key list');
    await expect(api.login({ username: 'ash', password: 'wrong' })).rejects.toThrow('bad pass');
    expect(onUnauth).toHaveBeenCalledTimes(3);
  });

  it('handles x402 payment_required, granted, and error responses', async () => {
    const challenge = {
      x402_version: 1,
      error: { code: 'payment_required', message: 'Pay first' },
      accepts: [],
    };
    const spy = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse(challenge, 402, { 'PAYMENT-REQUIRED': 'e30=' }))
      .mockResolvedValueOnce(jsonResponse({ product: { id: 'p1' }, content: 'secret', receipt: null }, 200))
      .mockResolvedValueOnce(jsonResponse(null, 404));
    vi.stubGlobal('fetch', spy);

    const r1 = await api.accessProduct('p1');
    expect(r1.kind).toBe('payment_required');
    if (r1.kind === 'payment_required') expect(r1.headerRaw).toBe('e30=');

    const r2 = await api.accessProduct('p1', 'pay-tok');
    expect(r2.kind).toBe('granted');
    const sentHeaders = spy.mock.calls[1][1].headers as Record<string, string>;
    expect(sentHeaders['PAYMENT-SIGNATURE']).toBe('pay-tok');
    expect(sentHeaders['X-Payment']).toBe('pay-tok');

    await expect(api.accessProduct('missing')).rejects.toThrow('404');
  });

  it('uses strictly GET and POST across all API endpoints and unwraps responses', async () => {
    setCsrfToken('tok');
    const methods = new Set<string>();
    const spy = vi.fn(async (url: string, init?: RequestInit) => {
      methods.add(init?.method ?? 'GET');
      if (url === '/api/v1/status') return jsonResponse(TEST_STATUS);
      if (url === '/api/v1/auth/api-keys' && init?.method === 'GET') return jsonResponse({ api_keys: [{ id: 'k1' }] });
      if (url === '/api/v1/auth/api-keys' && init?.method === 'POST') return jsonResponse({ api_key: { id: 'k2', key: 'oct_1' } });
      if (url === '/api/v1/codec/history') return jsonResponse([{ id: 'c1' }]);
      if (url === '/api/v1/peers' && init?.method === 'GET') return jsonResponse({});
      if (url === '/api/v1/providers' && init?.method === 'GET') return jsonResponse({ providers: [] });
      if (url === '/api/v1/admin/users' && init?.method === 'GET') return jsonResponse({ users: [TEST_USER] });
      if (url === '/api/v1/audit') return jsonResponse({ entries: [] });
      if (url === '/api/v1/sandbox/upload') return jsonResponse({ id: 'm1', name: 'm1', exports: [] });
      if (url === '/mcp') {
        return jsonResponse(
          { jsonrpc: '2.0', result: { ok: true } },
          200,
          { 'MCP-Protocol-Version': MCP_PROTOCOL_VERSION, 'MCP-Thread-Id': 't-1' },
        );
      }
      return jsonResponse({ ok: true });
    });
    vi.stubGlobal('fetch', spy);

    await api.getStatus();
    await api.getAgentCard();
    await api.getCsrf();
    await api.getMe();
    await api.changePassword({ current_password: 'a', new_password: 'b'.repeat(12) });
    expect(await api.listApiKeys()).toHaveLength(1);
    expect((await api.createApiKey({ label: 'ci', role: 'agent' })).id).toBe('k2');
    await api.revokeApiKey('k2');
    await api.setArmFault('arm-coral', { fault_mode: 'none' });
    await api.createArm({ name: 'Kelp', emoji: '🐙', role: 'r', specialty: 's', accent: '#14B8A6', tier: 'edge', capabilities: ['a'], base_cost_ukex: 500 });
    await api.previewRoute({ prompt: 'hi', max_budget_ukex: 50000 });
    await api.routeTask({ prompt: 'hi', strategy: 'balanced', require_bft: false, compress_payload: false, max_budget_ukex: 1000, mandate_id: null, preferred_provider_id: null, context_json: null });
    await api.listTasks();
    await api.getTask('t1');
    await api.getBftStatus();
    await api.proposeBlock({ topic: 't', payload: 'p' });
    await api.verifyBft();
    await api.encodeToon({ a: 1 });
    await api.decodeToon('a: 1');
    await api.compressGraphlink({ baseline: [1], current: [2], epsilon: 0.01, mode: 'i8' });
    await api.contextDelta({ previous_text: 'a', current_text: 'b' });
    expect(await api.getCodecHistory()).toHaveLength(1);
    await api.listMemory();
    await api.createMemory({ title: 't', content: 'c' });
    await api.searchMemory({ query: 't' });
    await api.pageMemory('m1', 'archival');
    await api.deleteMemory('m1');
    await api.getSandboxModules();
    await api.executeSandbox({ module_id: 'octo-math', function: 'fibonacci', args: [5], fuel_limit: 1000, max_memory_pages: 2 });
    expect((await api.uploadSandbox({ name: 'm1', description: 'd', wasm_b64: 'AGFzbQEAAAA=' })).id).toBe('m1');
    await api.getLedgerOverview();
    await api.transfer({ from_account: 'a', to_account: 'b', amount_ukex: 10, memo: 'm' });
    await api.verifyLedger();
    await api.getLedgerAnchor();
    await api.createMandate({ label: 'l', account_id: 'a', max_total_ukex: 100, max_per_tx_ukex: 10, allowed_categories: ['x'], ttl_seconds: 60 });
    await api.revokeMandate('md1');
    await api.listProducts();
    await api.publishProduct({ title: 't', summary: 's', category: 'c', producer_arm_id: 'arm-coral', content: 'body', base_price_ukex: 100, compute_tokens: 10 });
    await api.purchaseProduct('p1', { buyer_account_id: 'acct:operator', x402_nonce: 'n-1' });
    await api.getMeshEvents();
    await api.getMcpCatalog();
    await api.registerMcpServer({ name: 's', url: 'https://example.org/mcp' });
    const mcp = await api.callMcp('tools/list', undefined, 't-1');
    expect(mcp.echoedThreadId).toBe('t-1');
    expect(mcp.protocolVersion).toBe(MCP_PROTOCOL_VERSION);
    await api.callA2a('message/send', {});
    expect(await api.listPeers()).toEqual([]);
    await api.addPeer({ name: 'p', url: 'https://peer.example' });
    await api.probePeer('p1');
    expect(await api.listProviders()).toEqual([]);
    await api.addProvider({ name: 'o', kind: 'openai_compat', base_url: 'http://127.0.0.1:11434/v1' });
    await api.deleteProvider('pr1');
    await api.probeVoice({ transcript: 'hello' });
    expect(await api.listUsers()).toHaveLength(1);
    await api.createUser({ username: 'u', display_name: 'U', password: 'x'.repeat(12), role: 'viewer' });
    await api.deactivateUser('u1');
    expect(await api.getAudit()).toEqual([]);

    expect([...methods].sort()).toEqual(['GET', 'POST']);
    expect(buildVoiceWsUrl()).toMatch(/^wss?:\/\/.+\/api\/v1\/voice\/ws$/);
    expect(errorMessage(new ApiError(400, 'invalid_input', 'Bad input'))).toBe('Bad input');
    expect(errorMessage(new Error('Oops'))).toBe('Oops');
    expect(errorMessage('unknown', 'Fallback')).toBe('Fallback');
  });
});
