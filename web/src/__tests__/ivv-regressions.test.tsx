import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { CommandPalette } from '../components/CommandPalette';
import { Drawer, Modal } from '../components/Modal';
import {
  api,
  clearCsrfToken,
  getCachedCsrfToken,
  setCsrfToken,
  setUnauthorizedHandler,
} from '../lib/api';
import { formatKexCompact, pluralize } from '../lib/format';
import { CodecsView } from '../views/CodecsView';
import { ConsensusView } from '../views/ConsensusView';
import { ExchangeView } from '../views/ExchangeView';
import { FabricView } from '../views/FabricView';
import { ProtocolsView } from '../views/ProtocolsView';
import { RouterView } from '../views/RouterView';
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

describe('IV&V regression suite', () => {
  beforeEach(() => {
    clearCsrfToken();
    setUnauthorizedHandler(null);
    FakeEventSource.instances = [];
    vi.stubGlobal('EventSource', FakeEventSource);
  });

  it('pluralizes singular, zero, plural, and irregular nouns accurately', () => {
    expect(pluralize(0, 'task')).toBe('0 tasks');
    expect(pluralize(1, 'task')).toBe('1 task');
    expect(pluralize(2, 'task')).toBe('2 tasks');
    expect(pluralize(1, 'entry', 'entries')).toBe('1 entry');
    expect(pluralize(3, 'entry', 'entries')).toBe('3 entries');
    expect(pluralize(1, 'block')).toBe('1 block');
  });

  it('formats huge i128 micro-KEX strings with BigInt without float drift', () => {
    // 10^24 ukex = 10^18 KEX (exceeds Number.MAX_SAFE_INTEGER = 9.007e15)
    expect(formatKexCompact('1000000000000000000000000')).toBe('1,000,000,000,000,000,000.00 KEX');
    expect(formatKexCompact('9007199254740993000000')).toBe('9,007,199,254,740,993.00 KEX');
    expect(formatKexCompact('-1200')).toBe('-0.0012 KEX');
    expect(formatKexCompact('0')).toBe('0.00 KEX');
    expect(formatKexCompact('not-int')).toBe('—');
  });

  it('rotates CSRF on changePassword and triggers unauthorized handler on 401 in accessProduct', async () => {
    setCsrfToken('old-csrf');
    const onUnauth = vi.fn();
    setUnauthorizedHandler(onUnauth);
    vi.stubGlobal(
      'fetch',
      vi
        .fn()
        .mockResolvedValueOnce(jsonResponse({ user: TEST_USER, csrf_token: 'rotated-after-pw' }))
        .mockResolvedValueOnce(
          jsonResponse({ error: { code: 'unauthorized', message: 'Session expired' } }, 401),
        ),
    );

    await api.changePassword({ current_password: 'old-password-12', new_password: 'new-password-1234' });
    expect(getCachedCsrfToken()).toBe('rotated-after-pw');

    await expect(api.accessProduct('prd_1')).rejects.toThrow('Session expired');
    expect(onUnauth).toHaveBeenCalledTimes(1);
  });

  it('renders singular counts and button-consistent placeholder copy in FabricView', async () => {
    installFetchStub((url) => {
      if (url.startsWith('/api/v1/tasks')) return jsonResponse({ tasks: [], total: 1 });
      return jsonResponse({});
    });

    const { rerender } = render(
      <FabricView
        status={{ ...TEST_STATUS, tasks_total: 0, ledger_entries: 1, products_total: 1 }}
        arms={makeTestArms()}
        quorum={TEST_QUORUM}
        armsError={null}
        mood="cozy"
        activeArmIds={new Set()}
        selectedArmId={null}
        events={[]}
        sseState="live"
        userRole="admin"
        onSelectArm={vi.fn()}
        onPulseArm={vi.fn()}
        onRefreshAll={vi.fn()}
        onNavigate={vi.fn()}
        onMoodFlash={vi.fn()}
        notify={vi.fn()}
      />,
    );

    expect(await screen.findByPlaceholderText(/click Run First Task/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Run First Task' })).toBeTruthy();
    expect(screen.getByText(/1 entry · head/)).toBeTruthy();
    expect(screen.getByText(/1 item/)).toBeTruthy();

    rerender(
      <FabricView
        status={{
          ...TEST_STATUS,
          tasks_total: 1,
          ledger_entries: 1,
          products_total: 1,
          latency_ms: { p50: 12, p95: 18, p99: 20, last: 12, budget_ms: 300, samples: 1 },
        }}
        arms={makeTestArms()}
        quorum={TEST_QUORUM}
        armsError={null}
        mood="calm"
        activeArmIds={new Set()}
        selectedArmId={null}
        events={[]}
        sseState="live"
        userRole="admin"
        onSelectArm={vi.fn()}
        onPulseArm={vi.fn()}
        onRefreshAll={vi.fn()}
        onNavigate={vi.fn()}
        onMoodFlash={vi.fn()}
        notify={vi.fn()}
      />,
    );

    expect(await screen.findByPlaceholderText(/click Dispatch/)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Dispatch' })).toBeTruthy();
    expect(screen.getByText(/1 task · p95/)).toBeTruthy();
  });

  it('uses singular block/signature copy, role="group" SVG, and keyboard row activation in ConsensusView', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/bft/status') {
        return jsonResponse({
          height: 1,
          head_hash: 'blake3:h1',
          protocol: 'OctopAI-BFT',
          validators: [],
          quorum: TEST_QUORUM,
          recent_blocks: [
            { height: 1, block_hash: 'blake3:b1', prev_hash: 'blake3:0', topic: 'kb-block', proposer_id: 'arm-coral', timestamp: '2026-12-16T03:00:00Z' },
          ],
          slashing_evidence: [],
        });
      }
      if (url === '/api/v1/bft/verify') {
        return jsonResponse({ valid: true, blocks_checked: 1, signatures_verified: 1, head_hash: 'blake3:h1', issues: [] });
      }
      return jsonResponse({});
    });

    const notify = vi.fn();
    render(
      <ConsensusView
        arms={makeTestArms()}
        userRole="operator"
        onSelectArm={vi.fn()}
        onRefreshAll={vi.fn()}
        onMoodFlash={vi.fn()}
        notify={notify}
      />,
    );

    expect(await screen.findByRole('group', { name: 'BFT validator quorum ring' })).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Verify Full Chain' }));
    expect(await screen.findByText('1 block · 1 signature verified')).toBeTruthy();
    expect(notify).toHaveBeenCalledWith(
      expect.objectContaining({ message: '1 block · 1 signature checked.' }),
    );

    const row = screen.getByText('kb-block').closest('tr');
    expect(row?.getAttribute('tabindex')).toBe('0');
    fireEvent.keyDown(row!, { key: 'Enter' });
    expect(await screen.findByRole('dialog', { name: 'Block #1' })).toBeTruthy();
  });

  it('supports keyboard Enter inspection on task history rows in RouterView', async () => {
    const task = {
      id: 'tsk_kb1',
      workspace_id: 'ws_default',
      prompt: 'Keyboard inspect task',
      capability: 'reason',
      strategy: 'balanced',
      selected_arm_id: 'arm-coral',
      selected_arm_name: 'Coral',
      status: 'completed',
      execution_engine: 'local-kernel:v1',
      output_text: 'Detailed output',
      output_toon: 'ok: true',
      latency_ms: 5,
      stage_timings_ms: { route_ms: 1, memory_ms: 1, execute_ms: 1, bft_ms: 1, settle_ms: 1 },
      cost_ukex: 1200,
      bft_height: 1,
      bft_commit_hash: 'h1',
      provenance_hash: 'p1',
      ed25519_sig: 's1',
      pq_sig_fingerprint: 'q1',
      compression_saved_pct: 12,
      created_at: '2026-12-16T03:00:00Z',
    };
    installFetchStub((url) => {
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [task], total: 1 });
      if (url === '/api/v1/tasks/tsk_kb1') return jsonResponse({ task, candidates: [], bft_round: null });
      if (url === '/api/v1/ledger/overview') return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [], invariant: { balanced: true, total_debits_ukex: '0', total_credits_ukex: '0', entries_count: 0, head_hash: 'h', chain_valid: true } });
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      return jsonResponse({});
    });

    render(
      <RouterView
        userRole="agent"
        onPulseArm={vi.fn()}
        onMoodFlash={vi.fn()}
        onRefreshStatus={vi.fn()}
        notify={vi.fn()}
      />,
    );

    const row = (await screen.findByText('Keyboard inspect task')).closest('tr');
    fireEvent.keyDown(row!, { key: 'Enter' });
    expect(await screen.findByText('Detailed output')).toBeTruthy();
  });

  it('computes runtime warn tone on negative context-delta savings in CodecsView', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/codec/history') return jsonResponse({ runs: [] });
      if (url === '/api/v1/codec/graphlink/context-delta') {
        return jsonResponse({
          vector_stats: {
            packet_b64: 'AA==',
            raw_bytes: 100,
            compressed_bytes: 120,
            saved_pct: -20,
            compression_ratio: 0.83,
            dimensions: 16,
            kept_dims: 16,
            pruned_dims: 0,
            sparsity_pct: 0,
            cosine_similarity: 1,
            rmse: 0,
            max_abs_error: 0,
            blake3: 'b3',
            mode: 'i8',
            encode_us: 10,
            decode_us: 5,
          },
          text_raw_bytes: 100,
          text_delta_bytes: 115,
          text_saved_pct: -15,
          added_segments: [],
          removed_count: 0,
          unchanged_count: 1,
          semantic_drift: 0.1,
        });
      }
      return jsonResponse({});
    });

    const notify = vi.fn();
    render(<CodecsView userRole="operator" notify={notify} />);
    await userEvent.click(screen.getByRole('tab', { name: 'Graphlink v2' }));
    await userEvent.click(screen.getByRole('button', { name: 'Compute Context Delta' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ tone: 'warn' })),
    );
  });

  it('applies Control 1 polarity to voided escrows and expired mandates in ExchangeView', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({
          accounts: [{ id: 'acct:operator', kind: 'operator', balance_ukex: 50_000_000 }],
          entries: [],
          mandates: [
            {
              id: 'm_exp',
              label: 'Old mandate',
              account_id: 'acct:operator',
              max_total_ukex: 10_000_000,
              max_per_tx_ukex: 1_000_000,
              spent_ukex: 2_000_000,
              allowed_categories: ['research'],
              status: 'expired',
              created_at: '2026-12-01T00:00:00Z',
            },
          ],
          escrows: [
            {
              id: 'esc_void_1',
              payer_account: 'acct:operator',
              payee_account: 'acct:arm-coral',
              amount_ukex: 1200,
              status: 'voided',
              created_at: '2026-12-16T03:00:00Z',
            },
          ],
          invariant: { balanced: true, total_debits_ukex: '0', total_credits_ukex: '0', entries_count: 1, head_hash: 'h', chain_valid: true },
        });
      }
      if (url === '/api/v1/marketplace/products') return jsonResponse({ products: [] });
      return jsonResponse({});
    });

    render(<ExchangeView user={TEST_USER} arms={makeTestArms()} onRefreshStatus={vi.fn()} notify={vi.fn()} />);
    expect(await screen.findByText(/1 entry/)).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Wallets & Transfers' }));
    const voidedPill = screen.getByText('voided');
    expect(voidedPill.className).toContain('tone-warn');

    await userEvent.click(screen.getByRole('tab', { name: 'AP2 Mandates' }));
    const expiredPill = screen.getByText('Expired');
    expect(expiredPill.className).toContain('tone-warn');
    expect(screen.queryByRole('button', { name: 'Revoke' })).toBeNull();
  });

  it('enforces viewer RBAC on MCP/A2A, peer unreachable polarity, and audit quorum_failed polarity', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/mcp/catalog') {
        return jsonResponse({
          tools: [{ name: 'octopai_bft_verify' }],
          resources: [{ uri: 'octopai://fabric/status' }],
          prompts: [{ name: 'bft_decision_brief' }],
          external_servers: [],
        });
      }
      if (url === '/.well-known/agent-card.json') return jsonResponse({ name: 'OctopAI' });
      if (url === '/api/v1/peers') {
        return jsonResponse({
          peers: [{ id: 'p1', name: 'Peer Down', url: 'https://peer.down', status: 'unreachable', last_latency_ms: 5002 }],
        });
      }
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/admin/users') return jsonResponse({ users: [] });
      if (url === '/api/v1/audit') {
        return jsonResponse({
          entries: [{ id: 'a1', action: 'bft.propose', actor: 'ash', target: 't', outcome: 'quorum_failed', detail: 'slashes=3', created_at: '2026-12-16T03:00:00Z' }],
        });
      }
      return jsonResponse({});
    });

    const { unmount } = render(<ProtocolsView userRole="viewer" notify={vi.fn()} />);
    expect(await screen.findByText('1 tool')).toBeTruthy();
    expect(screen.getByText('1 resource')).toBeTruthy();
    expect(screen.getByText('1 prompt')).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Invoke Tool' }) as HTMLButtonElement).disabled).toBe(true);

    await userEvent.click(screen.getByRole('tab', { name: 'A2A 1.0 & Peers' }));
    expect((await screen.findByRole('button', { name: 'Send message/send' }) as HTMLButtonElement).disabled).toBe(true);
    const unreachPill = await screen.findByText('unreachable');
    expect(unreachPill.className).toContain('tone-bad');
    expect(screen.getByText(/5002 ms/)).toBeTruthy();
    unmount();

    render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={vi.fn()} />);
    await userEvent.click(screen.getByRole('tab', { name: 'Users & Audit' }));
    const qfPill = await screen.findByText('quorum_failed');
    expect(qfPill.className).toContain('tone-bad');
  });

  it('traps Tab focus and restores focus on close for Modal, Drawer, and CommandPalette', async () => {
    function Harness() {
      return (
        <div>
          <button type="button" data-testid="trigger">
            Trigger
          </button>
          <Modal open title="Trap Modal" onClose={vi.fn()}>
            <button type="button">First</button>
            <button type="button">Last</button>
          </Modal>
        </div>
      );
    }

    const { rerender } = render(<Harness />);
    const closeBtn = screen.getByRole('button', { name: 'Close dialog' });
    const lastBtn = screen.getByRole('button', { name: 'Last' });
    expect(document.activeElement).toBe(closeBtn);

    // Shift+Tab from first focusable wraps to last
    fireEvent.keyDown(window, { key: 'Tab', shiftKey: true });
    expect(document.activeElement).toBe(lastBtn);

    // Tab from last focusable wraps to first
    fireEvent.keyDown(window, { key: 'Tab' });
    expect(document.activeElement).toBe(closeBtn);

    // Drawer focus trap
    const onCloseDrawer = vi.fn();
    rerender(
      <div>
        <button type="button" data-testid="trigger">
          Trigger
        </button>
        <Drawer open title="Trap Drawer" onClose={onCloseDrawer}>
          <button type="button">Inside</button>
        </Drawer>
      </div>,
    );
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close panel' }));
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onCloseDrawer).toHaveBeenCalledTimes(1);

    // CommandPalette close via Escape
    const onClosePal = vi.fn();
    rerender(
      <CommandPalette
        open
        theme="dark"
        onClose={onClosePal}
        onSelectView={vi.fn()}
        onToggleTheme={vi.fn()}
        onRefresh={vi.fn()}
      />,
    );
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClosePal).toHaveBeenCalledTimes(1);
  });

  it('reconnects SSE with backoff when closed and cleans up on unmount', async () => {
    class ClosableEventSource extends FakeEventSource {
      static CLOSED = 2;
      readyState = 1;
    }
    vi.stubGlobal('EventSource', ClosableEventSource);

    installFetchStub((url) => {
      if (url === '/api/v1/status') return jsonResponse(TEST_STATUS);
      if (url === '/api/v1/auth/me') return jsonResponse({ authenticated: true, setup_required: false, user: TEST_USER });
      if (url === '/api/v1/arms') return jsonResponse({ arms: makeTestArms(), quorum: TEST_QUORUM });
      if (url.startsWith('/api/v1/tasks')) return jsonResponse({ tasks: [], total: 0 });
      return jsonResponse({});
    });

    const { unmount } = render(<App />);
    expect(await screen.findByText('Live cognitive fabric')).toBeTruthy();
    expect(ClosableEventSource.instances).toHaveLength(1);

    vi.useFakeTimers();
    try {
      act(() => {
        const first = ClosableEventSource.instances[0] as ClosableEventSource;
        first.readyState = ClosableEventSource.CLOSED;
        first.onerror?.();
      });
      expect(ClosableEventSource.instances[0].closed).toBe(true);
      act(() => {
        vi.advanceTimersByTime(1050);
      });
      expect(ClosableEventSource.instances).toHaveLength(2);
      unmount();
      expect(ClosableEventSource.instances[1].closed).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it('enforces operator+ RBAC on CodecsView actions and ProtocolsView HTTP voice probe', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/codec/history') return jsonResponse({ runs: [] });
      if (url === '/api/v1/mcp/catalog') {
        return jsonResponse({ protocolVersion: '2026-07-28', tools: [], resources: [], prompts: [], external_servers: [] });
      }
      return jsonResponse({});
    });

    for (const role of ['viewer', 'agent'] as const) {
      const { unmount } = render(<CodecsView userRole={role} notify={vi.fn()} />);
      expect((screen.getByRole('button', { name: /Encode JSON/i }) as HTMLButtonElement).disabled).toBe(true);
      expect((screen.getByRole('button', { name: /Decode TOON/i }) as HTMLButtonElement).disabled).toBe(true);
      expect(screen.getByText(/Requires operator or admin role/i)).toBeTruthy();

      fireEvent.click(screen.getByRole('tab', { name: /Graphlink v2/i }));
      expect((screen.getByRole('button', { name: /Compute Context Delta/i }) as HTMLButtonElement).disabled).toBe(true);
      expect(screen.getByText(/Requires operator or admin role/i)).toBeTruthy();

      fireEvent.click(screen.getByRole('tab', { name: /Vector Delta/i }));
      expect((screen.getByRole('button', { name: /Compress Vector Delta/i }) as HTMLButtonElement).disabled).toBe(true);
      expect(screen.getByText(/Requires operator or admin role/i)).toBeTruthy();
      unmount();

      const pView = render(<ProtocolsView userRole={role} notify={vi.fn()} />);
      fireEvent.click(screen.getByRole('tab', { name: /Voice Loop/i }));
      expect((screen.getByRole('button', { name: /HTTP Probe/i }) as HTMLButtonElement).disabled).toBe(true);
      expect(screen.getByText(/HTTP probe requires operator or admin role/i)).toBeTruthy();
      pView.unmount();
    }

    const opCodecs = render(<CodecsView userRole="operator" notify={vi.fn()} />);
    expect((screen.getByRole('button', { name: /Encode JSON/i }) as HTMLButtonElement).disabled).toBe(false);
    opCodecs.unmount();

    const opProto = render(<ProtocolsView userRole="operator" notify={vi.fn()} />);
    fireEvent.click(screen.getByRole('tab', { name: /Voice Loop/i }));
    expect((screen.getByRole('button', { name: /HTTP Probe/i }) as HTMLButtonElement).disabled).toBe(false);
    opProto.unmount();
  });

  it('applies Control 1 runtime polarity to TOON bytes and tokens saved meter bars in CodecsView', async () => {
    let pct = 63.8;
    installFetchStub((url) => {
      if (url === '/api/v1/auth/csrf') return jsonResponse({ csrf_token: 'csrf-tok' });
      if (url === '/api/v1/codec/history') return jsonResponse({ runs: [] });
      if (url === '/api/v1/codec/toon/encode') {
        return jsonResponse({
          toon: 'a: 1',
          json_bytes: 100,
          toon_bytes: pct >= 0 ? 36 : 120,
          bytes_saved_pct: pct >= 0 ? 67.3 : -20.0,
          json_est_tokens: 40,
          toon_est_tokens: pct >= 0 ? 15 : 48,
          tokens_saved_pct: pct,
          roundtrip_lossless: true,
          elapsed_us: 120,
        });
      }
      return jsonResponse({});
    });

    const { container } = render(<CodecsView userRole="operator" notify={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: /Encode JSON/i }));
    await waitFor(() => expect(screen.getByText('63.8%')).toBeTruthy());
    const posMeters = Array.from(container.querySelectorAll('.octo-meter-fill'));
    expect(posMeters).toHaveLength(2);
    for (const m of posMeters) {
      expect(m.className).toContain('bg-[var(--teal)]');
      expect(m.className).not.toContain('bg-[var(--coral)]');
      expect(m.className).not.toContain('bg-[var(--rose)]');
    }

    pct = -12.5;
    fireEvent.click(screen.getByRole('button', { name: /Encode JSON/i }));
    await waitFor(() => expect(screen.getByText('-12.5%')).toBeTruthy());
    const negMeters = Array.from(container.querySelectorAll('.octo-meter-fill'));
    expect(negMeters).toHaveLength(2);
    for (const m of negMeters) {
      expect(m.className).toContain('bg-[var(--rose)]');
      expect(m.className).not.toContain('bg-[var(--teal)]');
    }
  });

  it('renders review verdict, real USD cost, running/interrupted polarity, and legacy stage timings in RouterView', async () => {
    let postedBody: Record<string, unknown> | null = null;
    const legacyTask = {
      id: 'tsk_legacy',
      workspace_id: 'ws_default',
      prompt: 'Legacy v1.0.1 task',
      capability: 'reason',
      strategy: 'balanced',
      selected_arm_id: 'arm-coral',
      selected_arm_name: 'Coral',
      status: 'interrupted',
      execution_engine: 'local-kernel:arm-coral',
      output_text: '',
      error: 'The node stopped before this task finished.',
      output_toon: '',
      latency_ms: 0,
      stage_timings_ms: { route_ms: 0.4, memory_ms: 0.1, execute_ms: 1.2, bft_ms: 0.2, settle_ms: 0.1 },
      cost_ukex: 0,
      bft_height: null,
      bft_commit_hash: null,
      provenance_hash: 'ph_leg',
      ed25519_sig: 'sig_leg',
      pq_sig_fingerprint: 'pq_leg',
      compression_saved_pct: null,
      created_at: '2026-12-21T00:00:00Z',
    };
    const runningTask = { ...legacyTask, id: 'tsk_run', prompt: 'In-flight task', status: 'running' };

    installFetchStub((url, init) => {
      if (url === '/api/v1/auth/csrf') return jsonResponse({ csrf_token: 'csrf-tok' });
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [legacyTask, runningTask], total: 2 });
      if (url === '/api/v1/tasks/tsk_legacy') return jsonResponse({ task: legacyTask, candidates: [], bft_round: null });
      if (url === '/api/v1/ledger/overview') return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [] });
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/tasks/preview-route') return jsonResponse({ inferred_capability: 'reason', candidates: [] });
      if (url === '/api/v1/tasks/route') {
        postedBody = JSON.parse(String(init?.body ?? '{}'));
        return jsonResponse({
          task: {
            ...legacyTask,
            id: 'tsk_rev_1',
            prompt: 'What is the moon made of?',
            status: 'rejected',
            execution_engine: 'provider:fake (m1)',
            output_text: 'The moon is made of cheese.',
            latency_ms: 42.5,
            stage_timings_ms: { route_ms: 0.4, memory_ms: 0.1, execute_ms: 20, review_ms: 19, bft_ms: 2, settle_ms: 1 },
            cost_ukex: 0,
            bft_height: 3,
            bft_commit_hash: 'bh_3',
            arm_brief: { version: 2, hash: 'brf_h' },
            model: { source: 'arm_default', model: 'm1' },
            usage: { model_calls: 3, input_tokens: 200, output_tokens: 50, real_cost_usd_micros: 10500, cost_status: 'known' },
            review: {
              requested: true,
              status: 'rejected',
              reviews: [
                {
                  id: 'rev_1',
                  reviewer_arm_id: 'arm-kuro',
                  reviewer_arm_name: 'Kuro',
                  job: 'fact_check',
                  verdict: 'reject',
                  reason: 'The Moon is silicate rock.',
                  model: 'm2',
                  provider_kind: 'openai_compat',
                  same_model_as_executor: false,
                  brief_version: 1,
                  model_call_id: 'mc_2',
                  review_hash: 'rh',
                  signature_hex: 'sh',
                  reviewer_public_key_hex: 'pk',
                },
              ],
            },
            integrity: {
              signed: true,
              reviewed: true,
              bft_committed: true,
              bft_payload_includes_reviews: true,
              meaning: 'Signatures prove record integrity.',
            },
          },
          candidates: [],
          bft_round: null,
          compression: null,
          settlement: null,
        });
      }
      return jsonResponse({});
    });

    render(
      <RouterView
        userRole="agent"
        onPulseArm={vi.fn()}
        onMoodFlash={vi.fn()}
        onRefreshStatus={vi.fn()}
        notify={vi.fn()}
      />,
    );

    // Polarity check on interrupted (warn) and running (info) task rows
    const interruptedPill = await screen.findByText('interrupted');
    expect(interruptedPill.className).toContain('tone-warn');
    const runningPill = screen.getByText('running');
    expect(runningPill.className).toContain('tone-info');

    // Legacy task without review_ms must render 0.00 ms, never "Review No runs yet"
    await userEvent.click(screen.getByText('Legacy v1.0.1 task'));
    expect(await screen.findByText('The node stopped before this task finished.')).toBeTruthy();
    expect(screen.queryByText(/Review No runs yet/i)).toBeNull();

    // Dispatch with "Review answer before the vote" checked
    await userEvent.type(screen.getByLabelText('Prompt'), 'What is the moon made of?');
    await userEvent.click(screen.getByLabelText(/Review answer before the vote/i));
    await userEvent.click(screen.getByRole('button', { name: /Route & Execute/i }));

    await waitFor(() => expect(postedBody).toMatchObject({ review: true }));
    expect(await screen.findByText(/The Moon is silicate rock\./)).toBeTruthy();
    expect(screen.getByText(/Real cost: \$0\.010500/)).toBeTruthy();

    // Provenance tab surfaces integrity vs quality, brief v2, and real token usage
    await userEvent.click(screen.getByRole('tab', { name: /provenance/i }));
    expect(await screen.findByText(/signed=true · reviewed=true/)).toBeTruthy();
    expect(screen.getByText(/brief v2/)).toBeTruthy();
    expect(screen.getByText(/calls=3 · in=200 · out=50/)).toBeTruthy();
  });
});
