// OctopAI v1.1.1 — Web Studio hardening & coverage tests (Quality & Costs, Direct Links, Background Tasks, WS gating, Validation, Loading)
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { clearCsrfToken, setCsrfToken } from '../lib/api';
import { ExchangeView } from '../views/ExchangeView';
import { FabricView } from '../views/FabricView';
import { ProtocolsView } from '../views/ProtocolsView';
import { RouterView } from '../views/RouterView';
import { SandboxView } from '../views/SandboxView';
import { SettingsView } from '../views/SettingsView';
import {
  installFetchStub,
  jsonResponse,
  makeTestArms,
  TEST_QUORUM,
  TEST_STATUS,
  TEST_TASK,
  TEST_USER,
} from './helpers';

const LEDGER_INVARIANT = {
  balanced: true,
  chain_valid: true,
  total_debits_ukex: '0',
  total_credits_ukex: '0',
  entries_count: 0,
  head_hash: 'blake3:head',
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

describe('Web Studio hardening suite', () => {
  beforeEach(() => {
    clearCsrfToken();
    setCsrfToken('b'.repeat(64));
  });

  it('wires Settings Quality & Costs tab for model prices, arm briefs, arm default model, reviewer stats, and model calls', async () => {
    const calls: Array<{ url: string; method: string; body?: unknown }> = [];
    const arms = makeTestArms();
    installFetchStub((url, init) => {
      const method = init?.method ?? 'GET';
      const body = init?.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ url, method, body });
      if (url === '/api/v1/providers') {
        return jsonResponse({
          providers: [
            {
              id: 'prov-1',
              name: 'Local Ollama',
              kind: 'openai_compat',
              base_url: 'http://127.0.0.1:11434/v1',
              model: 'llama3.2',
              has_api_key: false,
            },
          ],
        });
      }
      if (url === '/api/v1/model-prices' && method === 'GET') {
        return jsonResponse({
          prices: [
            {
              id: 'mp-1',
              model: 'gpt-4o-mini',
              provider_kind: 'openai_compat',
              input_usd_micros_per_mtok: 150_000,
              output_usd_micros_per_mtok: 600_000,
              effective_from: '2026-12-01T00:00:00Z',
              note: 'baseline',
              created_by: 'admin',
              created_at: '2026-12-01T00:00:00Z',
            },
          ],
          unit: 'usd_micros_per_mtok',
          note: 'ok',
        });
      }
      if (url === '/api/v1/model-prices' && method === 'POST') {
        return jsonResponse({ price: { id: 'mp-2', model: 'claude-3-7', input_usd_micros_per_mtok: 3_000_000, output_usd_micros_per_mtok: 15_000_000, effective_from: '2026-12-20T00:00:00Z', note: '', created_by: 'admin', created_at: '2026-12-20T00:00:00Z' } });
      }
      if (url.startsWith('/api/v1/model-calls')) {
        return jsonResponse({
          model_calls: [
            {
              id: 'mc-1',
              task_id: 'task-42',
              purpose: 'execute',
              arm_id: 'arm-coral',
              provider_id: 'prov-1',
              provider_name: 'Local Ollama',
              provider_kind: 'openai_compat',
              model: 'llama3.2',
              reported_model: 'llama3.2',
              status: 'completed',
              input_tokens: 120,
              output_tokens: 45,
              price_id: 'mp-1',
              cost_usd_micros: 45,
              error: null,
              latency_ms: 82,
              started_at: '2026-12-20T00:00:00Z',
              completed_at: '2026-12-20T00:00:01Z',
            },
          ],
        });
      }
      if (url === '/api/v1/reviews/stats') {
        return jsonResponse({
          reviewers: [
            {
              reviewer_arm_id: 'arm-vega',
              reviewer_arm_name: 'Vega',
              reviews: 12,
              approve: 10,
              reject: 2,
              abstain: 0,
              reject_rate: 0.166,
              same_model_as_executor: 0,
              never_rejects: false,
              always_rejects: false,
            },
          ],
          never_rejects_threshold: 5,
          always_rejects_threshold: 5,
          note: 'ok',
        });
      }
      if (url === '/api/v1/arms') {
        return jsonResponse({ arms, quorum: TEST_QUORUM });
      }
      if (url.endsWith('/brief') && method === 'GET') {
        return jsonResponse({
          arm_id: arms[0].id,
          current: {
            id: 'br-1',
            arm_id: arms[0].id,
            version: 2,
            purpose: 'Plan cleanly',
            refuse: 'Missing data',
            good_result: 'Actionable steps',
            brief_hash: 'h1',
            created_by: 'admin',
            created_at: '2026-12-20T00:00:00Z',
          },
          history: [],
          model: { default_provider_id: 'prov-1', default_model: 'llama3.2' },
        });
      }
      if (url.endsWith('/brief') && method === 'POST') {
        return jsonResponse({ brief: { id: 'br-2', version: 3 } });
      }
      if (url.endsWith('/model') && method === 'POST') {
        return jsonResponse({ arm_id: arms[0].id, model: { default_provider_id: 'prov-1', default_model: 'llama3.3' } });
      }
      return jsonResponse({});
    });

    const notify = vi.fn();
    render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={notify} />);
    await userEvent.click(screen.getByRole('tab', { name: 'Quality & Costs' }));

    expect(await screen.findByText('gpt-4o-mini')).toBeTruthy();
    expect(screen.getByText('task-42')).toBeTruthy();
    expect(screen.getByText('Vega')).toBeTruthy();
    expect(await screen.findByText(/Active brief v2/)).toBeTruthy();

    // Add a model price
    await userEvent.type(screen.getByLabelText('Model name'), 'claude-3-7');
    await userEvent.selectOptions(screen.getByLabelText('Adapter (optional)'), 'anthropic');
    await userEvent.type(screen.getByLabelText('Input USD / 1M tok'), '3');
    await userEvent.type(screen.getByLabelText('Output USD / 1M tok'), '15');
    await userEvent.click(screen.getByRole('button', { name: 'Save Model Price' }));
    await waitFor(() =>
      expect(calls.some((c) => c.url === '/api/v1/model-prices' && c.method === 'POST')).toBe(true),
    );

    // Save arm brief
    const purposeBox = screen.getByLabelText('Purpose');
    await userEvent.clear(purposeBox);
    await userEvent.type(purposeBox, 'Verify plans with precision');
    await userEvent.click(screen.getByRole('button', { name: 'Save Arm Brief' }));
    await waitFor(() =>
      expect(calls.some((c) => c.url.endsWith('/brief') && c.method === 'POST')).toBe(true),
    );

    // Save default model
    const modelInput = screen.getByLabelText('Model override (optional)');
    await userEvent.clear(modelInput);
    await userEvent.type(modelInput, 'llama3.3');
    await userEvent.click(screen.getByRole('button', { name: 'Save Default Model' }));
    await waitFor(() =>
      expect(calls.some((c) => c.url.endsWith('/model') && c.method === 'POST')).toBe(true),
    );
  });

  it('decouples Users and Audit loading and surfaces blank validation errors in SettingsView', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/auth/api-keys') return jsonResponse({ api_keys: [] });
      if (url === '/api/v1/admin/users') return jsonResponse({ users: [TEST_USER] });
      if (url === '/api/v1/audit') {
        return jsonResponse({ error: { code: 'internal_error', message: 'Audit query failed.' } }, 500);
      }
      return jsonResponse({});
    });

    render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={vi.fn()} />);
    await screen.findByText('Not configured');

    // Blank provider submit shows validation error instead of silently ignoring
    fireEvent.submit(screen.getByRole('button', { name: 'Save Provider' }).closest('form') as HTMLFormElement);
    expect(screen.getByText('Enter a provider name and base URL.')).toBeTruthy();

    // Blank API key submit shows validation error
    await userEvent.click(screen.getByRole('tab', { name: 'API Keys' }));
    await screen.findByText('No API keys yet');
    fireEvent.submit(screen.getByRole('button', { name: 'Create API Key' }).closest('form') as HTMLFormElement);
    expect(screen.getByText('Enter a label for the new API key.')).toBeTruthy();

    // Users still render even when /api/v1/audit fails
    await userEvent.click(screen.getByRole('tab', { name: 'Users & Audit' }));
    expect(await screen.findByText(`@${TEST_USER.username}`)).toBeTruthy();
    expect(await screen.findByText('Audit query failed.')).toBeTruthy();
  });

  it('wires background task submit and cancel in RouterView and shows initial loading state', async () => {
    const tasksGate = deferred<Response>();
    const runningTask = { ...TEST_TASK, id: 'task-bg-1', status: 'running' as const };
    const cancelledTask = { ...runningTask, status: 'cancelled' as const };
    let submittedBg = false;
    let cancelled = false;
    installFetchStub((url, init) => {
      if (url.startsWith('/api/v1/tasks?')) {
        if (!submittedBg) return tasksGate.promise;
        return jsonResponse({ tasks: [cancelled ? cancelledTask : runningTask], total: 1 });
      }
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [], invariant: LEDGER_INVARIANT });
      }
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/tasks' && init?.method === 'POST') {
        submittedBg = true;
        return jsonResponse({ task: runningTask }, 202);
      }
      if (url === '/api/v1/tasks/task-bg-1/cancel' && init?.method === 'POST') {
        cancelled = true;
        return jsonResponse({ task: cancelledTask });
      }
      return jsonResponse({});
    });

    const notify = vi.fn();
    render(
      <RouterView
        userRole="operator"
        onPulseArm={vi.fn()}
        onMoodFlash={vi.fn()}
        onRefreshStatus={vi.fn()}
        notify={notify}
      />,
    );
    expect(screen.getByText('Loading task history…')).toBeTruthy();
    await act(async () => {
      tasksGate.resolve(jsonResponse({ tasks: [], total: 0 }));
    });
    expect(await screen.findByText('No runs yet')).toBeTruthy();

    await userEvent.type(screen.getByLabelText('Prompt'), 'Run long check');
    await userEvent.click(screen.getByLabelText('Run in background'));
    await userEvent.click(screen.getByRole('button', { name: 'Submit Background Task' }));

    expect(await screen.findByRole('button', { name: 'Cancel Task' })).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Cancel Task' }));
    await waitFor(() => expect(cancelled).toBe(true));
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Task cancelled' }));
  });

  it('wires Direct Links tab, gates Voice WS Turn by role, surfaces WS error frames, and validates blank forms in ProtocolsView', async () => {
    const sentFrames: string[] = [];
    let activeWs: FakeWs | null = null;
    class FakeWs {
      onopen: (() => void) | null = null;
      onclose: (() => void) | null = null;
      onerror: (() => void) | null = null;
      onmessage: ((ev: { data: string }) => void) | null = null;
      constructor(_url: string) {
        activeWs = this;
        queueMicrotask(() => this.onopen?.());
      }
      send(data: string | ArrayBuffer) {
        sentFrames.push(String(data));
      }
      close() {
        this.onclose?.();
      }
    }
    vi.stubGlobal('WebSocket', FakeWs);

    installFetchStub((url) => {
      if (url === '/api/v1/mcp/catalog') return jsonResponse({ tools: [], resources: [], prompts: [] });
      if (url === '/.well-known/agent-card.json') return jsonResponse({ name: 'OctopAI' });
      if (url === '/api/v1/peers') return jsonResponse({ peers: [] });
      if (url === '/api/v1/links') {
        return jsonResponse({
          enabled: true,
          device: { id: 'dev-alpha', name: 'Field Relay 1' },
          key_exprs: ['octopai/mesh/**'],
          events: { delivered: 14, undelivered: 1, missed: 0, too_large: 0, received: 9, refused: 0 },
          peers: [
            {
              name: 'Field Node 2',
              id: 'dev-beta',
              role: 'member',
              connected: true,
              via_relay: false,
              links: [{ link: 'udp', up: true, round_trip_ms: 12.4, loss: 0 }],
            },
          ],
        });
      }
      return jsonResponse({});
    });

    try {
      const notify = vi.fn();
      const adminRender = render(<ProtocolsView userRole="admin" notify={notify} />);
      await screen.findByText('No external MCP servers registered.');

      // Blank MCP server submit shows validation error
      fireEvent.submit(screen.getByRole('button', { name: 'Add' }).closest('form') as HTMLFormElement);
      expect(screen.getByText('Enter both a server name and URL.')).toBeTruthy();

      // Blank peer submit shows validation error
      await userEvent.click(screen.getByRole('tab', { name: 'A2A 1.0 & Peers' }));
      await screen.findByText('No federated peers configured yet.');
      fireEvent.submit(screen.getByRole('button', { name: 'Add' }).closest('form') as HTMLFormElement);
      expect(screen.getByText('Enter both a peer name and URL.')).toBeTruthy();

      // Direct Links tab renders live peer and delivery stats
      await userEvent.click(screen.getByRole('tab', { name: 'Direct Links' }));
      expect(await screen.findByText('Field Relay 1')).toBeTruthy();
      expect(screen.getByText('Field Node 2')).toBeTruthy();
      expect(screen.getByText(/udp \(up, 12\.4 ms\)/)).toBeTruthy();
      adminRender.unmount();

      // Viewer cannot click Send WS Turn even when WS is open, and {type: 'error'} frames alert visibly
      render(<ProtocolsView userRole="viewer" notify={notify} />);
      await userEvent.click(screen.getByRole('tab', { name: 'Voice Loop (300 ms)' }));
      expect(screen.getByText('HTTP probe and WebSocket turns require operator or admin role.')).toBeTruthy();
      await userEvent.click(screen.getByRole('button', { name: 'Connect WebSocket' }));
      await screen.findByRole('button', { name: 'Disconnect WS' });
      const wsTurnBtn = screen.getByRole('button', { name: 'Send WS Turn' }) as HTMLButtonElement;
      expect(wsTurnBtn.disabled).toBe(true);

      await act(async () => {
        activeWs?.onmessage?.({
          data: JSON.stringify({
            type: 'error',
            code: 'forbidden',
            message: 'Voice turns require operator or admin role.',
          }),
        });
      });
      expect(screen.getByText('Voice turns require operator or admin role.')).toBeTruthy();
      expect(notify).toHaveBeenCalledWith(
        expect.objectContaining({
          title: 'Voice WebSocket error',
          message: 'Voice turns require operator or admin role.',
          tone: 'bad',
        }),
      );
      expect(sentFrames.length).toBe(0);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('enforces the 100 ukex minimum price on ExchangeView and shows viewer role hints across views', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({
          accounts: [{ id: 'acct:operator', kind: 'operator', balance_ukex: 100_000_000 }],
          entries: [],
          mandates: [],
          escrows: [],
          invariant: LEDGER_INVARIANT,
        });
      }
      if (url === '/api/v1/marketplace/products') return jsonResponse({ products: [] });
      if (url === '/api/v1/sandbox/modules') return jsonResponse({ modules: [], recent_runs: [] });
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [], total: 0 });
      return jsonResponse({});
    });

    // Agent attempts to publish below 100 ukex (0.00005 KEX = 50 ukex)
    const ex = render(
      <ExchangeView user={TEST_USER} arms={makeTestArms()} onRefreshStatus={vi.fn()} notify={vi.fn()} />,
    );
    await userEvent.click(await screen.findByRole('button', { name: 'Publish Product' }));
    const dialog = within(screen.getByRole('dialog', { name: 'Publish value-add product' }));
    await userEvent.type(dialog.getByLabelText('Title'), 'Micro dataset');
    const priceInput = dialog.getByLabelText('Base price (KEX)');
    await userEvent.clear(priceInput);
    await userEvent.type(priceInput, '0.00005');
    await userEvent.type(dialog.getByLabelText('Protected content'), 'Payload');
    await userEvent.click(dialog.getByRole('button', { name: 'Sign & Publish' }));
    expect(dialog.getByText('Base price must be at least 0.0001 KEX (100 ukex).')).toBeTruthy();
    ex.unmount();

    // Viewer role hints on ExchangeView, SandboxView, and FabricView
    const viewerEx = render(
      <ExchangeView
        user={{ ...TEST_USER, role: 'viewer' }}
        arms={makeTestArms()}
        onRefreshStatus={vi.fn()}
        notify={vi.fn()}
      />,
    );
    expect(
      await screen.findByText('Publishing or purchasing products requires agent, operator, or admin role.'),
    ).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'Wallets & Transfers' }));
    expect(screen.getByText('Posting transfers requires operator or admin role.')).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'AP2 Mandates' }));
    expect(screen.getByText('Creating mandates requires operator or admin role.')).toBeTruthy();
    viewerEx.unmount();

    const sb = render(<SandboxView userRole="viewer" onRefreshStatus={vi.fn()} notify={vi.fn()} />);
    expect(await screen.findByText('Uploading custom modules requires operator or admin role.')).toBeTruthy();
    sb.unmount();

    render(
      <FabricView
        status={TEST_STATUS}
        arms={makeTestArms()}
        quorum={TEST_QUORUM}
        armsError={null}
        mood="calm"
        activeArmIds={new Set()}
        selectedArmId={null}
        events={[]}
        sseState="live"
        userRole="viewer"
        onSelectArm={vi.fn()}
        onPulseArm={vi.fn()}
        onRefreshAll={vi.fn()}
        onNavigate={vi.fn()}
        onMoodFlash={vi.fn()}
        notify={vi.fn()}
      />,
    );
    expect(await screen.findByText('Dispatching tasks requires the agent, operator, or admin role.')).toBeTruthy();
  });
});
