import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { AuthScreen } from '../components/AuthScreen';
import { clearCsrfToken } from '../lib/api';
import { ConsensusView } from '../views/ConsensusView';
import { ExchangeView } from '../views/ExchangeView';
import { ProtocolsView } from '../views/ProtocolsView';
import { SettingsView } from '../views/SettingsView';
import {
  FakeEventSource,
  installFetchStub,
  jsonResponse,
  makeTestArms,
  TEST_QUORUM,
  TEST_STATUS,
  TEST_USER,
} from './helpers';

describe('regression, contract-shape, and edge-case tests', () => {
  beforeEach(() => {
    clearCsrfToken();
    FakeEventSource.instances = [];
    vi.stubGlobal('EventSource', FakeEventSource);
  });

  it('walks App through unauthenticated login, all 9 views, mobile nav, arm drawer, and SSE error', async () => {
    let authed = false;
    installFetchStub((url, init) => {
      if (url === '/api/v1/status') return jsonResponse(TEST_STATUS);
      if (url === '/api/v1/auth/me') return jsonResponse({ authenticated: authed, setup_required: false, user: authed ? TEST_USER : null });
      if (url === '/api/v1/auth/login' && init?.method === 'POST') {
        authed = true;
        return jsonResponse({ user: TEST_USER, csrf_token: 'tok-login' });
      }
      if (url === '/api/v1/arms') return jsonResponse({ arms: makeTestArms(), quorum: TEST_QUORUM });
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [], total: 0 });
      if (url === '/api/v1/bft/status') return jsonResponse({ height: 0, head_hash: 'h0', protocol: 'OctopAI-BFT', validators: [], quorum: TEST_QUORUM, recent_blocks: [], slashing_evidence: [] });
      if (url === '/api/v1/codec/history') return jsonResponse({ runs: [] });
      if (url === '/api/v1/memory') return jsonResponse({ items: [], stats: { working_count: 0, working_tokens: 0, working_budget_tokens: 4096, semantic_count: 0, archival_count: 0, total_count: 0, archival_saved_bytes: 0, qdrant_bridge: 'not_configured' } });
      if (url === '/api/v1/sandbox/modules') return jsonResponse({ modules: [], recent_runs: [] });
      if (url === '/api/v1/ledger/overview') return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [], invariant: { balanced: true, total_debits_ukex: '0', total_credits_ukex: '0', entries_count: 0, head_hash: 'h', chain_valid: true } });
      if (url === '/api/v1/marketplace/products') return jsonResponse({ products: [] });
      if (url === '/api/v1/mcp/catalog') return jsonResponse({ tools: [], resources: [], prompts: [], external_servers: [] });
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      return jsonResponse({});
    });

    render(<App />);
    expect(await screen.findByText('Welcome back')).toBeTruthy();

    await userEvent.type(screen.getByLabelText('Username'), 'ash');
    await userEvent.type(screen.getByLabelText('Password'), 'Pelagic-Reef-Otti-2026!');
    await userEvent.click(screen.getByRole('button', { name: 'Sign In' }));
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();
    expect(screen.getByText('Signed in as admin · Default workspace')).toBeTruthy();

    // SSE error -> Reconnecting
    // The stream opens in an effect that can run just after the heading appears.
    await waitFor(() => expect(FakeEventSource.instances).toHaveLength(1));
    act(() => {
      FakeEventSource.instances[0].onerror?.();
    });
    expect(screen.getAllByText('Reconnecting').length).toBeGreaterThan(0);

    // Empty activity drawer
    await userEvent.click(screen.getByLabelText('Toggle live activity drawer'));
    expect(screen.getByText('No events recorded yet')).toBeTruthy();
    await userEvent.click(screen.getByLabelText('Close panel'));

    // Click Coral arm -> open inspector -> route with capability
    fireEvent.click(screen.getByRole('button', { name: /Inspect Coral/ }));
    await userEvent.click(await screen.findByRole('button', { name: 'reason' }));
    expect(await screen.findByText('Task composer')).toBeTruthy();

    // Keyboard shortcuts across remaining views (3, 5, 6, 7, 8, 9)
    fireEvent.keyDown(window, { key: '3' });
    expect(await screen.findByText('No blocks finalized yet')).toBeTruthy();
    fireEvent.keyDown(window, { key: '5' });
    expect(await screen.findByText('No memories stored yet')).toBeTruthy();
    fireEvent.keyDown(window, { key: '6' });
    expect(await screen.findByText('No modules loaded')).toBeTruthy();
    fireEvent.keyDown(window, { key: '7' });
    expect(await screen.findByText('No products listed yet')).toBeTruthy();
    fireEvent.keyDown(window, { key: '8' });
    expect(await screen.findByText('No external MCP servers registered.')).toBeTruthy();
    fireEvent.keyDown(window, { key: '9' });
    expect(await screen.findByText('Not configured')).toBeTruthy();

    // Mobile nav open & close + theme toggle + Route Task CTA
    await userEvent.click(screen.getByLabelText('Open navigation'));
    await userEvent.click(screen.getByLabelText('Close navigation'));
    await userEvent.click(screen.getByLabelText('Switch to light theme'));
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    await userEvent.click(screen.getByRole('button', { name: 'Route Task' }));
    expect(await screen.findByText('Task composer')).toBeTruthy();

    // User menu -> Account & settings
    await userEvent.click(screen.getByLabelText('User menu'));
    await userEvent.click(screen.getByRole('button', { name: 'Account & settings' }));
    expect(await screen.findByText('Model & storage providers')).toBeTruthy();
  });

  it('validates AuthScreen loading state, password length bounds, and tab switching', async () => {
    render(
      <AuthScreen
        status={null}
        statusError={null}
        setupRequired={false}
        theme="dark"
        onToggleTheme={vi.fn()}
        onRetryStatus={vi.fn()}
        onAuthenticated={vi.fn()}
      />,
    );
    expect(screen.getByText('Reading live node status…')).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'Create Workspace' }));
    await userEvent.type(screen.getByLabelText('Username'), 'ash');
    await userEvent.click(screen.getByRole('button', { name: 'Create Workspace' }));
    expect(screen.getByText('Password must be at least 12 characters long.')).toBeTruthy();

    fireEvent.change(screen.getByLabelText('Password'), { target: { value: 'a'.repeat(257) } });
    await userEvent.click(screen.getByRole('button', { name: 'Create Workspace' }));
    expect(screen.getByText(/256 characters or fewer/)).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Sign In' }));
    expect(screen.getByText('Welcome back')).toBeTruthy();
  });

  it('renders exact Rust BFT fields (prev_hash, validator_name, evidence_hash_a/b) and failed verify', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/bft/status') {
        return jsonResponse({
          height: 2,
          head_hash: 'blake3:h2',
          protocol: 'OctopAI-BFT',
          validators: [],
          quorum: { ...TEST_QUORUM, healthy: 5, quarantined: 3, can_finalize: false },
          recent_blocks: [
            { height: 2, block_hash: 'blake3:bbbb2222222222', prev_hash: 'blake3:aaaa1111111111', topic: 'rust-shape', proposer_id: 'arm-vega', timestamp: '2026-12-16T03:10:00Z' },
          ],
          slashing_evidence: [
            { id: 's1', validator_id: 'arm-kuro', validator_name: 'Kuro', height: 2, reason: 'equivocation', evidence_hash_a: 'blake3:aaa111', evidence_hash_b: 'blake3:bbb222333444555666', slashed_ukex: 1_000_000 },
          ],
        });
      }
      if (url === '/api/v1/bft/verify') {
        return jsonResponse({ valid: false, blocks_checked: 2, signatures_verified: 10, head_hash: 'blake3:h2', issues: ['Signature mismatch at #2'] });
      }
      return jsonResponse({});
    });
    const arms = makeTestArms();
    arms[3].status = 'quarantined';
    render(
      <ConsensusView
        arms={arms}
        userRole="viewer"
        onSelectArm={vi.fn()}
        onRefreshAll={vi.fn()}
        onMoodFlash={vi.fn()}
        notify={vi.fn()}
      />,
    );
    expect(await screen.findByText('Below quorum')).toBeTruthy();
    expect(screen.getByText('Requires operator or admin role.')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: '2 rogue' }));
    await userEvent.click(screen.getByRole('button', { name: 'Verify Full Chain' }));
    expect(await screen.findByText('Chain proof failed')).toBeTruthy();
    expect(screen.getByText('Signature mismatch at #2')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: /Slashing evidence \(1\)/ }));
    expect(screen.getByText(/blake3:aaa111/)).toBeTruthy();
  });

  it('renders exact Rust voice turn_result shape, Web Speech API, and invalid JSON errors in ProtocolsView', async () => {
    class FakeSpeech {
      lang = '';
      interimResults = false;
      onresult: ((ev: unknown) => void) | null = null;
      onerror: (() => void) | null = null;
      onend: (() => void) | null = null;
      start() {
        this.onresult?.({ results: [[{ transcript: 'hello otti' }]] });
        this.onend?.();
      }
      stop() {}
    }
    vi.stubGlobal('SpeechRecognition', FakeSpeech);

    installFetchStub((url) => {
      if (url === '/api/v1/mcp/catalog') return jsonResponse({ tools: [], resources: [], prompts: [], external_servers: [] });
      if (url.startsWith('/api/v1/mesh/events')) return jsonResponse({ events: [], topics: [] });
      if (url === '/api/v1/voice/probe') {
        return jsonResponse({
          type: 'turn_result',
          transcript: 'hello otti',
          inferred_capability: 'route',
          selected_arm_id: 'arm-vega',
          selected_arm_name: 'Vega',
          measured_reason_ms: 0.42,
          reported_stt_ms: 85,
          reported_tts_ms: 60,
          total_ms: 145.42,
          within_reason_budget: true,
          within_total_budget: true,
          budget: { total_ms: 300, stt_ms: 150, reason_ms: 50, tts_ms: 100 },
        });
      }
      return jsonResponse({});
    });

    render(<ProtocolsView userRole="admin" notify={vi.fn()} />);
    fireEvent.change(screen.getByLabelText('Arguments (JSON)'), { target: { value: '{bad' } });
    await userEvent.click(screen.getByRole('button', { name: 'Invoke Tool' }));
    expect(screen.getByText('Tool arguments must be valid JSON.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Mesh Pub/Sub' }));
    expect(await screen.findByText('No mesh events yet')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('JSON payload'), { target: { value: '{bad' } });
    await userEvent.click(screen.getByRole('button', { name: 'Publish Event' }));
    expect(screen.getByText('Mesh payload must be valid JSON.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Voice Loop (300 ms)' }));
    await userEvent.click(screen.getByRole('button', { name: 'Speak' }));
    expect((screen.getByLabelText('Transcript') as HTMLTextAreaElement).value).toBe('hello otti');
    await userEvent.click(screen.getByRole('button', { name: 'HTTP Probe' }));
    expect(await screen.findByText('Vega')).toBeTruthy();
    expect(screen.getByText('0.42 ms')).toBeTruthy();
    expect(screen.getByText('85.0 ms')).toBeTruthy();
    expect(screen.getByText('60.0 ms')).toBeTruthy();

    vi.unstubAllGlobals();
  });

  it('handles ExchangeView empty states and SettingsView validation/empty states', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({
          accounts: [{ id: 'acct:operator', kind: 'operator', balance_ukex: 100_000_000 }],
          entries: [],
          mandates: [],
          escrows: [],
          invariant: { balanced: false, total_debits_ukex: '10', total_credits_ukex: '0', entries_count: 0, head_hash: 'h', chain_valid: false },
        });
      }
      if (url === '/api/v1/marketplace/products') return jsonResponse({ products: [] });
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/auth/api-keys') return jsonResponse({ api_keys: [] });
      if (url === '/api/v1/admin/users') return jsonResponse({ users: [] });
      if (url === '/api/v1/audit') return jsonResponse({ entries: [] });
      return jsonResponse({});
    });

    const { unmount } = render(
      <ExchangeView user={TEST_USER} arms={[]} onRefreshStatus={vi.fn()} notify={vi.fn()} />,
    );
    expect(await screen.findByText(/Invariant alert/)).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'Wallets & Transfers' }));
    expect(screen.getByText('No pending or recorded escrows yet.')).toBeTruthy();
    await userEvent.clear(screen.getByLabelText('Amount (KEX)'));
    await userEvent.type(screen.getByLabelText('Amount (KEX)'), '0');
    await userEvent.click(screen.getByRole('button', { name: 'Post Transfer' }));
    expect(screen.getByText(/valid positive KEX transfer amount/)).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'AP2 Mandates' }));
    expect(screen.getByText('No mandates yet')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Sign & Create Mandate' }));
    expect(screen.getByText(/Provide a label/)).toBeTruthy();
    unmount();

    render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={vi.fn()} />);
    expect(await screen.findByText('Not configured')).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'API Keys' }));
    expect(await screen.findByText('No API keys yet')).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'Account & Arms' }));
    await userEvent.click(screen.getByRole('button', { name: 'Update Password' }));
    expect(screen.getByText('New password must be at least 12 characters.')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Register Arm' }));
    expect(screen.getByText(/Enter an arm name/)).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'Users & Audit' }));
    await waitFor(() => expect(screen.getByText('No audit events recorded yet.')).toBeTruthy());
    await userEvent.click(screen.getByRole('button', { name: 'Create User' }));
    expect(screen.getByText(/12\+ character password/)).toBeTruthy();
  });
});
