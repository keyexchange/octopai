import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { clearCsrfToken } from '../lib/api';
import { ProtocolsView } from '../views/ProtocolsView';
import { SettingsView } from '../views/SettingsView';
import {
  APP_VERSION,
  FakeEventSource,
  installFetchStub,
  jsonResponse,
  makeTestArms,
  TEST_QUORUM,
  TEST_STATUS,
  TEST_USER,
} from './helpers';

class FakeWebSocket {
  static instances: FakeWebSocket[] = [];
  url: string;
  sent: unknown[] = [];
  onopen: (() => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onmessage: ((ev: { data: string }) => void) | null = null;

  constructor(url: string) {
    this.url = url;
    FakeWebSocket.instances.push(this);
  }
  send(data: unknown) {
    this.sent.push(data);
  }
  close() {
    this.onclose?.();
  }
}

describe('ProtocolsView, SettingsView, and App shell', () => {
  beforeEach(() => {
    clearCsrfToken();
    FakeEventSource.instances = [];
    FakeWebSocket.instances = [];
    vi.stubGlobal('EventSource', FakeEventSource);
    vi.stubGlobal('WebSocket', FakeWebSocket);
  });

  it('exercises MCP, A2A & peers, Mesh, and Voice Loop in ProtocolsView', async () => {
    const notify = vi.fn();
    installFetchStub((url, init) => {
      if (url === '/api/v1/mcp/catalog') {
        return jsonResponse({
          tools: [{ name: 'octopai_bft_verify', description: 'Verify chain' }],
          resources: [{ uri: 'octopai://status' }],
          prompts: [{ name: 'audit' }],
          external_servers: [{ id: 's1', name: 'Ext', url: 'https://ext.example/mcp' }],
        });
      }
      if (url === '/mcp') {
        return jsonResponse({ jsonrpc: '2.0', result: { valid: true } }, 200, {
          'MCP-Protocol-Version': '2026-07-28',
          'MCP-Thread-Id': 'thread-studio-1',
        });
      }
      if (url === '/api/v1/mcp/servers') return jsonResponse({ ok: true });
      if (url === '/.well-known/agent-card.json') return jsonResponse({ name: 'OctopAI', version: APP_VERSION });
      if (url === '/api/v1/peers' && init?.method === 'GET') {
        return jsonResponse({ peers: [{ id: 'peer-1', name: 'Beta', url: 'https://beta.example', status: 'online' }] });
      }
      if (url === '/api/v1/peers' && init?.method === 'POST') return jsonResponse({ ok: true });
      if (url === '/api/v1/peers/peer-1/probe') return jsonResponse({ ok: true });
      if (url === '/a2a') return jsonResponse({ jsonrpc: '2.0', result: { id: 'a2a-1', status: 'completed' } });
      if (url.startsWith('/api/v1/mesh/events')) {
        return jsonResponse({
          events: [{ id: 'me-1', key_expr: 'octopai/fabric/ping', payload: { ok: true }, created_at: '2026-12-16T03:00:00Z' }],
          topics: [{ key_expr: 'octopai/fabric/ping', count: 1 }],
        });
      }
      if (url === '/api/v1/mesh/publish') return jsonResponse({ ok: true });
      if (url === '/api/v1/voice/probe') {
        return jsonResponse({ stt_ms: 92, reason_ms: 12, tts_ms: 80, total_ms: 184, budget_ms: 300, within_budget: true, reply: 'All eight arms are healthy.' });
      }
      return jsonResponse({});
    });

    render(<ProtocolsView userRole="admin" notify={notify} />);
    expect(await screen.findByText('Verify chain')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Invoke Tool' }));
    expect(await screen.findByText('Thread: thread-studio-1')).toBeTruthy();

    await userEvent.type(screen.getByLabelText('MCP server name'), 'Docs');
    await userEvent.type(screen.getByLabelText('MCP server URL'), 'https://docs.example/mcp');
    await userEvent.click(screen.getByRole('button', { name: 'Add' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'External MCP server registered' })));

    // A2A & peers
    await userEvent.click(screen.getByRole('tab', { name: 'A2A 1.0 & Peers' }));
    expect(await screen.findByText('Beta')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Send message/send' }));
    expect(await screen.findByText(/a2a-1/)).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Probe' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Probed Beta' })));
    await userEvent.type(screen.getByLabelText('Peer name'), 'Gamma');
    await userEvent.type(screen.getByLabelText('Peer URL'), 'https://gamma.example');
    await userEvent.click(screen.getByRole('button', { name: 'Add' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Peer added' })));

    // Mesh
    await userEvent.click(screen.getByRole('tab', { name: 'Mesh Pub/Sub' }));
    expect(await screen.findByText('octopai/fabric/ping (1)')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Publish Event' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Published to mesh' })));

    // Voice loop
    await userEvent.click(screen.getByRole('tab', { name: 'Voice Loop (300 ms)' }));
    expect(screen.getByText('Browser speech input unavailable')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'HTTP Probe' }));
    expect(await screen.findByText('Within 300 ms budget')).toBeTruthy();
    expect(screen.getByText('All eight arms are healthy.')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Connect WebSocket' }));
    const ws = FakeWebSocket.instances[0];
    act(() => ws.onopen?.());
    await userEvent.click(screen.getByRole('button', { name: 'Send WS Turn' }));
    await userEvent.click(screen.getByRole('button', { name: 'Send PCM Frame' }));
    expect(ws.sent).toHaveLength(2);
    act(() => ws.onmessage?.({ data: JSON.stringify({ type: 'turn', total_ms: 340, budget_ms: 300 }) }));
    expect(await screen.findByText('Over 300 ms budget')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Disconnect WS' }));
  });

  it('exercises all SettingsView tabs for admin and hides admin tab for viewer', async () => {
    const notify = vi.fn();
    installFetchStub((url, init) => {
      if (url === '/api/v1/providers' && init?.method === 'GET') {
        return jsonResponse({
          providers: [{ id: 'pr-1', name: 'Local Ollama', kind: 'openai_compat', base_url: 'http://127.0.0.1:11434/v1', model: 'llama3.2', has_api_key: true, key_hint: '••••1234' }],
        });
      }
      if (url === '/api/v1/providers' && init?.method === 'POST') return jsonResponse({ ok: true });
      if (url === '/api/v1/providers/pr-1/delete') return jsonResponse({ ok: true });
      if (url === '/api/v1/auth/api-keys' && init?.method === 'GET') {
        return jsonResponse({ api_keys: [{ id: 'k-1', label: 'CLI', role: 'agent', prefix: 'oct_abcd', created_at: '2026-12-16T03:00:00Z' }] });
      }
      if (url === '/api/v1/auth/api-keys' && init?.method === 'POST') {
        return jsonResponse({ id: 'k-2', label: 'CI', role: 'agent', prefix: 'oct_9999', key: 'oct_9999_secret', created_at: '2026-12-16T03:00:00Z' });
      }
      if (url === '/api/v1/auth/api-keys/k-1/revoke') return jsonResponse({ ok: true });
      if (url === '/api/v1/auth/password') return jsonResponse({ ok: true });
      if (url === '/api/v1/arms' && init?.method === 'POST') return jsonResponse({ ok: true });
      if (url === '/api/v1/admin/users' && init?.method === 'GET') {
        return jsonResponse({
          users: [TEST_USER, { ...TEST_USER, id: 'usr-2', username: 'bob', display_name: 'Bob', role: 'viewer' }],
        });
      }
      if (url === '/api/v1/admin/users' && init?.method === 'POST') return jsonResponse({ ok: true });
      if (url === '/api/v1/admin/users/usr-2/deactivate') return jsonResponse({ ok: true });
      if (url === '/api/v1/audit') {
        return jsonResponse({
          entries: [{ id: 'au-1', action: 'auth.login', actor_username: 'ash', target: 'usr-1', entry_hash: 'blake3:audit1234', created_at: '2026-12-16T03:00:00Z' }],
        });
      }
      return jsonResponse({});
    });

    const { rerender } = render(
      <SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={notify} />,
    );
    expect(await screen.findByText('••••1234')).toBeTruthy();
    await userEvent.selectOptions(screen.getByLabelText('Adapter'), 'qdrant');
    await userEvent.type(screen.getByLabelText('Name'), 'Qdrant Local');
    await userEvent.click(screen.getByRole('button', { name: 'Save Provider' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Provider saved' })));
    await userEvent.click(screen.getByLabelText('Remove Local Ollama'));
    await userEvent.click(screen.getByRole('button', { name: 'Remove' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Provider removed' })));

    // API keys
    await userEvent.click(screen.getByRole('tab', { name: 'API Keys' }));
    expect(await screen.findByText('CLI')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Key label'), 'CI');
    await userEvent.click(screen.getByRole('button', { name: 'Create API Key' }));
    expect(await screen.findByText('oct_9999_secret')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Hide' }));
    await userEvent.click(screen.getByRole('button', { name: 'Revoke' }));
    await userEvent.click(screen.getByRole('button', { name: 'Revoke key' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'API key revoked' })));

    // Account & custom arm
    await userEvent.click(screen.getByRole('tab', { name: 'Account & Arms' }));
    await userEvent.type(screen.getByLabelText('Current password'), 'OldPass12345!');
    await userEvent.type(screen.getByLabelText('New password'), 'NewStrongPass12345!');
    await userEvent.click(screen.getByRole('button', { name: 'Update Password' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Password updated' })));

    await userEvent.type(screen.getByLabelText('Name'), 'Kelp');
    await userEvent.click(screen.getByRole('button', { name: 'Register Arm' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Custom arm registered' })));

    // Users & audit
    await userEvent.click(screen.getByRole('tab', { name: 'Users & Audit' }));
    expect(await screen.findByText('auth.login')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('New username'), 'carol');
    await userEvent.type(screen.getByLabelText('New user password'), 'CarolStrongPass123!');
    await userEvent.click(screen.getByRole('button', { name: 'Create User' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'User created' })));
    await userEvent.click(screen.getByRole('button', { name: 'Deactivate' }));
    await userEvent.click(screen.getAllByRole('button', { name: 'Deactivate' }).at(-1)!);
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'User deactivated' })));

    // About
    await userEvent.click(screen.getByRole('tab', { name: 'About' }));
    expect(screen.getByText(`OctopAI v${APP_VERSION}`)).toBeTruthy();
    expect(screen.getByRole('link', { name: 'Ash Mozano' }).getAttribute('href')).toBe('https://github.com/amozano');
    expect(screen.getByRole('link', { name: 'Lars Mæhlum' }).getAttribute('href')).toBe('https://github.com/maehluml');

    // Viewer cannot see Users & Audit
    rerender(
      <SettingsView user={{ ...TEST_USER, role: 'viewer' }} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={notify} />,
    );
    expect(screen.queryByRole('tab', { name: 'Users & Audit' })).toBeNull();
  });

  it('boots App, connects SSE, handles shortcuts, switches views, and logs out cleanly', async () => {
    const assignSpy = vi.fn();
    Object.defineProperty(window, 'location', {
      configurable: true,
      value: { ...window.location, assign: assignSpy },
    });
    let authed = true;
    installFetchStub((url) => {
      if (url === '/api/v1/status') return jsonResponse(TEST_STATUS);
      if (url === '/api/v1/auth/me') return jsonResponse({ authenticated: authed, setup_required: false, user: authed ? TEST_USER : null });
      if (url === '/api/v1/arms') return jsonResponse({ arms: makeTestArms(), quorum: TEST_QUORUM });
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [], total: 0 });
      if (url === '/api/v1/codec/history') return jsonResponse({ history: [] });
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/ledger/overview') return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [], invariant: { balanced: true, total_debits_ukex: '0', total_credits_ukex: '0', entries_count: 0, head_hash: 'h', chain_valid: true } });
      if (url === '/api/v1/auth/logout') {
        authed = false;
        return jsonResponse({ ok: true });
      }
      return jsonResponse({});
    });

    render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();

    // The stream opens in an effect that can run just after the heading appears.
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    const es = FakeEventSource.instances[0];
    expect(es.url).toBe('/api/v1/events');
    act(() => {
      es.onopen?.();
      es.emit('heartbeat', {});
      es.emit('task', { selected_arm_id: 'arm-coral', selected_arm_name: 'Coral', status: 'completed' });
    });
    expect(await screen.findByText('Task completed on Coral')).toBeTruthy();

    // Activity drawer
    await userEvent.click(screen.getByLabelText('Toggle live activity drawer'));
    expect(screen.getByRole('dialog', { name: 'Live activity' })).toBeTruthy();
    await userEvent.click(screen.getByLabelText('Close panel'));

    // Sidebar collapse & expand + keyboard shortcut + Cmd+K
    await userEvent.click(screen.getByLabelText('Collapse sidebar'));
    await userEvent.click(screen.getByLabelText('Expand sidebar'));
    fireEvent.keyDown(window, { key: '4' });
    expect(await screen.findByRole('tab', { name: 'TOON Studio' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(screen.getByRole('dialog', { name: 'Quick command palette' })).toBeTruthy();
    fireEvent.keyDown(screen.getByLabelText('Search commands'), { key: 'Escape' });

    // Sign out clears state and redirects to /
    await userEvent.click(screen.getByLabelText('User menu'));
    await userEvent.click(screen.getByRole('button', { name: 'Sign out' }));
    await waitFor(() => expect(assignSpy).toHaveBeenCalledWith('/'));
    expect(window.localStorage.getItem('auth_token')).toBeNull();
  });
});
