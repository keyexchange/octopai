// OctopAI v1.1.1 — Functional tests: every failed request or invalid input is shown to the user
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { ErrorBoundary } from '../components/ErrorBoundary';
import { Modal } from '../components/Modal';
import { CommandPalette } from '../components/CommandPalette';
import { clearCsrfToken, setCsrfToken } from '../lib/api';
import { CodecsView } from '../views/CodecsView';
import { ConsensusView } from '../views/ConsensusView';
import { ExchangeView } from '../views/ExchangeView';
import { FabricView } from '../views/FabricView';
import { MemoryView } from '../views/MemoryView';
import { ProtocolsView } from '../views/ProtocolsView';
import { RouterView } from '../views/RouterView';
import { SandboxView } from '../views/SandboxView';
import { SettingsView } from '../views/SettingsView';
import {
  FakeEventSource,
  installFetchStub,
  jsonResponse,
  makeTestArms,
  TEST_QUORUM,
  TEST_STATUS,
  TEST_TASK,
  TEST_USER,
} from './helpers';

const fail = (message: string, status = 500) =>
  jsonResponse({ error: { code: status === 400 ? 'bad_request' : 'internal_error', message } }, status);

const isGet = (init?: RequestInit) => !init?.method || init.method === 'GET';

/** jsdom's File has no arrayBuffer(), so give the test file a real one over the same bytes. */
function fileWithBytes(bytes: number[], name: string): File {
  const data = new Uint8Array(bytes);
  const file = new File([data], name);
  Object.defineProperty(file, 'arrayBuffer', { value: async () => data.buffer });
  return file;
}

const INVARIANT = {
  balanced: true,
  chain_valid: true,
  total_debits_ukex: '0',
  total_credits_ukex: '0',
  entries_count: 2,
  head_hash: 'blake3:head',
};

const MEMORY_STATS = {
  working_count: 1,
  semantic_count: 0,
  archival_count: 0,
  working_tokens: 10,
  working_budget_tokens: 1000,
  archival_saved_bytes: 0,
  qdrant_bridge: 'not_configured',
};

const MEMORY_ITEM = {
  id: 'mem-1',
  title: 'Quorum policy',
  content: 'Six of eight signatures finalize a block.',
  tier: 'working',
  tags: ['bft'],
  salience: 0.7,
  created_at: '2026-12-16T03:00:00Z',
};

describe('functional: error states are shown, not swallowed', () => {
  beforeEach(() => {
    clearCsrfToken();
    setCsrfToken('a'.repeat(64));
    FakeEventSource.instances = [];
    vi.stubGlobal('EventSource', FakeEventSource);
  });

  it('App: shows why node status or arms could not be read and retries on request', async () => {
    let statusOk = false;
    let armsOk = false;
    installFetchStub((url) => {
      if (url === '/api/v1/status') return statusOk ? jsonResponse(TEST_STATUS) : fail('Node is starting up.', 503);
      if (url === '/api/v1/auth/me') return jsonResponse({ authenticated: false, setup_required: false, user: null });
      if (url === '/api/v1/auth/login') return jsonResponse({ user: TEST_USER, csrf_token: 'b'.repeat(64) });
      if (url === '/api/v1/arms') {
        return armsOk ? jsonResponse({ arms: makeTestArms(), quorum: TEST_QUORUM }) : fail('Arm registry is locked.');
      }
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [], total: 0 });
      return jsonResponse({});
    });
    render(<App />);
    expect(await screen.findByText('Node is starting up.')).toBeTruthy();
    expect(screen.getByText(/Node status unavailable/)).toBeTruthy();
    statusOk = true;
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(await screen.findByText(`OctopAI v${TEST_STATUS.version}`)).toBeTruthy();
    expect(screen.queryByText('Node is starting up.')).toBeNull();

    await userEvent.type(screen.getByLabelText('Username'), 'ash');
    await userEvent.type(screen.getByLabelText('Password'), 'correct horse battery');
    await userEvent.click(screen.getByRole('button', { name: 'Sign In' }));
    expect(await screen.findByText('Arm registry is locked.')).toBeTruthy();
    expect(screen.getByText(/Could not load arm topology/)).toBeTruthy();
    // The welcome notice names the workspace in plain words.
    expect(screen.getByText('Signed in as admin · Default workspace')).toBeTruthy();
    armsOk = true;
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.queryByText('Arm registry is locked.')).toBeNull());
    expect(screen.getByRole('button', { name: /^Inspect Coral,/ })).toBeTruthy();
  });

  it('FabricView: reports failed task loads and failed or unfinished quick routes', async () => {
    let tasksOk = false;
    let routeMode: 'error' | 'quorum_failed' = 'error';
    const routeBodies: Array<Record<string, unknown>> = [];
    installFetchStub((url, init) => {
      if (url.startsWith('/api/v1/tasks?')) return tasksOk ? jsonResponse({ tasks: [], total: 0 }) : fail('Task store offline.');
      if (url === '/api/v1/tasks/route') {
        routeBodies.push(JSON.parse(String(init?.body)) as Record<string, unknown>);
        if (routeMode === 'error') return fail('No eligible arm within budget.', 400);
        return jsonResponse({ task: { ...TEST_TASK, status: 'quorum_failed' }, settlement: null, candidates: [] });
      }
      return jsonResponse({});
    });
    const notify = vi.fn();
    const onMoodFlash = vi.fn();
    const onPulseArm = vi.fn();
    const onNavigate = vi.fn();
    const onRefreshAll = vi.fn();
    render(
      <FabricView
        status={TEST_STATUS}
        arms={makeTestArms()}
        quorum={TEST_QUORUM}
        armsError="Arm registry is locked."
        mood="calm"
        activeArmIds={new Set()}
        selectedArmId={null}
        events={[]}
        sseState="live"
        userRole="operator"
        onSelectArm={vi.fn()}
        onPulseArm={onPulseArm}
        onRefreshAll={onRefreshAll}
        onNavigate={onNavigate}
        onMoodFlash={onMoodFlash}
        notify={notify}
      />,
    );
    expect(await screen.findByText('Task store offline.')).toBeTruthy();
    const retries = screen.getAllByRole('button', { name: 'Retry' });
    // First Retry belongs to the arm banner, second to the task chart.
    await userEvent.click(retries[0]);
    expect(onRefreshAll).toHaveBeenCalledTimes(1);
    tasksOk = true;
    await userEvent.click(retries[1]);
    await waitFor(() => expect(screen.queryByText('Task store offline.')).toBeNull());
    await userEvent.click(screen.getByRole('button', { name: 'Open Router Studio' }));
    expect(onNavigate).toHaveBeenCalledWith('router');

    await userEvent.type(screen.getByLabelText('Quick task prompt'), 'Check quorum');
    await userEvent.click(screen.getByRole('button', { name: 'Run First Task' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(
        expect.objectContaining({ title: 'Task dispatch failed', message: 'No eligible arm within budget.', tone: 'bad' }),
      ),
    );
    expect(onMoodFlash).toHaveBeenLastCalledWith('alert');
    expect(routeBodies[0]).toMatchObject({ prompt: 'Check quorum', max_budget_ukex: 50_000, require_bft: true });

    routeMode = 'quorum_failed';
    await userEvent.click(screen.getByRole('button', { name: 'Run First Task' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Routed to Coral', tone: 'warn' })),
    );
    // A task that did not complete must not show the happy mood.
    expect(onMoodFlash).toHaveBeenLastCalledWith('alert');
    expect(onMoodFlash).not.toHaveBeenCalledWith('joy');
    expect(onPulseArm).toHaveBeenCalledWith('arm-coral');
  });

  it('RouterView: reports failed loads, previews, lookups, and an invalid budget', async () => {
    const props = {
      userRole: 'operator' as const,
      onPulseArm: vi.fn(),
      onMoodFlash: vi.fn(),
      onRefreshStatus: vi.fn(),
      notify: vi.fn(),
    };
    let listOk = false;
    let routeCalls = 0;
    installFetchStub((url) => {
      if (url.startsWith('/api/v1/tasks?')) return listOk ? jsonResponse({ tasks: [TEST_TASK], total: 1 }) : fail('Task store offline.');
      if (url === '/api/v1/ledger/overview') return fail('Ledger busy.');
      if (url === '/api/v1/providers') return fail('Providers unavailable.');
      if (url === '/api/v1/tasks/preview-route') return fail('Scoring unavailable.');
      if (url === '/api/v1/tasks/task-1') return fail('Task not found.', 404);
      if (url === '/api/v1/tasks/route') {
        routeCalls += 1;
        return fail('Budget too low for any arm.', 400);
      }
      return jsonResponse({});
    });
    const first = render(<RouterView {...props} />);
    expect(await screen.findByText('Task store offline.')).toBeTruthy();
    first.unmount();

    listOk = true;
    render(<RouterView {...props} />);
    const row = (await screen.findByText('Coral')).closest('tr') as HTMLElement;
    fireEvent.click(row);
    await waitFor(() =>
      expect(props.notify).toHaveBeenCalledWith(
        expect.objectContaining({ title: 'Could not load task', message: 'Task not found.', tone: 'bad' }),
      ),
    );

    // Preview and dispatch both need a prompt.
    fireEvent.submit(screen.getByLabelText('Prompt').closest('form') as HTMLFormElement);
    expect(screen.getByText('Please enter a prompt to route.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Prompt'), 'Summarize quorum rules');
    await userEvent.click(screen.getByRole('button', { name: 'Preview route' }));
    expect(await screen.findByText('Scoring unavailable.')).toBeTruthy();

    await userEvent.clear(screen.getByLabelText('Max budget (KEX)'));
    await userEvent.type(screen.getByLabelText('Max budget (KEX)'), 'abc');
    await userEvent.click(screen.getByRole('button', { name: 'Route & Execute Task' }));
    expect(screen.getByText('Enter a valid positive KEX budget (up to 6 decimal places).')).toBeTruthy();
    expect(routeCalls).toBe(0);

    await userEvent.clear(screen.getByLabelText('Max budget (KEX)'));
    await userEvent.type(screen.getByLabelText('Max budget (KEX)'), '0.000001');
    await userEvent.type(screen.getByLabelText('JSON context (optional)'), 'not json');
    await userEvent.click(screen.getByRole('button', { name: 'Route & Execute Task' }));
    expect(screen.getByText('Optional JSON context is not valid JSON.')).toBeTruthy();
    await userEvent.clear(screen.getByLabelText('JSON context (optional)'));
    await userEvent.click(screen.getByRole('button', { name: 'Route & Execute Task' }));
    expect(await screen.findByText('Budget too low for any arm.')).toBeTruthy();
    expect(routeCalls).toBe(1);
    expect(props.onMoodFlash).toHaveBeenLastCalledWith('alert');
  });

  it('ConsensusView: reports failed loads, proposals, and verification', async () => {
    let statusOk = false;
    installFetchStub((url) => {
      if (url === '/api/v1/bft/status') {
        if (!statusOk) return fail('BFT store locked.');
        return jsonResponse({
          protocol: 'OctopAI-BFT',
          height: 1,
          head_hash: 'blake3:head',
          quorum: TEST_QUORUM,
          validators: [
            { arm_id: 'arm-coral', name: 'Coral', status: 'healthy', fault_mode: 'none' },
            { arm_id: 'arm-nori', name: 'Nori', status: 'healthy', fault_mode: 'none' },
          ],
          recent_blocks: [{ height: 1, hash: 'blake3:blk1', topic: 'fabric/policy', proposer_id: 'arm-coral', created_at: '2026-12-16T03:00:00Z' }],
          slashing_evidence: [],
        });
      }
      if (url === '/api/v1/bft/propose') return fail('Only default-workspace operators may propose global BFT rounds.', 403);
      if (url === '/api/v1/bft/verify') return fail('Chain store unreadable.');
      return jsonResponse({});
    });
    const notify = vi.fn();
    const onMoodFlash = vi.fn();
    render(
      <ConsensusView
        arms={[]}
        userRole="operator"
        onSelectArm={vi.fn()}
        onRefreshAll={vi.fn()}
        onMoodFlash={onMoodFlash}
        notify={notify}
      />,
    );
    expect(await screen.findByText('BFT store locked.')).toBeTruthy();
    statusOk = true;
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(screen.queryByText('BFT store locked.')).toBeNull());

    // With no arm list from the shell, presets fall back to the validators the node reported.
    await userEvent.click(screen.getByRole('button', { name: '1 rogue' }));
    expect((screen.getByLabelText('Fault drill for Coral') as HTMLSelectElement).value).toBe('equivocate');
    expect((screen.getByLabelText('Fault drill for Nori') as HTMLSelectElement).value).toBe('none');
    await userEvent.selectOptions(screen.getByLabelText('Fault drill for Nori'), 'silent');
    expect(screen.getByText('0 honest vs 6 required')).toBeTruthy();

    await userEvent.clear(screen.getByLabelText('Topic'));
    await userEvent.click(screen.getByRole('button', { name: 'Propose & Finalize Block' }));
    expect(screen.getByText('Both topic and payload are required to propose a block.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Topic'), 'fabric/policy');
    await userEvent.click(screen.getByRole('button', { name: 'Propose & Finalize Block' }));
    expect(await screen.findByText('Only default-workspace operators may propose global BFT rounds.')).toBeTruthy();
    expect(onMoodFlash).toHaveBeenLastCalledWith('alert');

    await userEvent.click(screen.getByRole('button', { name: 'Verify Full Chain' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(
        expect.objectContaining({ title: 'Verification failed', message: 'Chain store unreadable.', tone: 'bad' }),
      ),
    );

    fireEvent.click(screen.getByText('fabric/policy').closest('tr') as HTMLElement);
    expect(screen.getByRole('dialog', { name: 'Block #1' })).toBeTruthy();
    await userEvent.click(screen.getByLabelText('Close panel'));
    await userEvent.click(screen.getByRole('button', { name: /Slashing evidence \(0\)/ }));
    expect(screen.getByText('No slashing events')).toBeTruthy();
    await userEvent.click(screen.getByLabelText('Close panel'));
    expect(screen.queryByText('No slashing events')).toBeNull();
  });

  it('ExchangeView: reports failed loads, purchases, transfers, mandates, and proofs', async () => {
    let loadOk = false;
    let accessShouldChallenge = false;
    let priceRose = false;
    installFetchStub((url, init) => {
      if (url === '/api/v1/ledger/overview') {
        if (!loadOk) return fail('Ledger busy.');
        return jsonResponse({
          accounts: [
            { id: 'acct:operator', kind: 'operator', balance_ukex: 100_000_000 },
            { id: 'acct:arm-coral', kind: 'arm', balance_ukex: 25_000_000 },
          ],
          entries: [],
          mandates: [
            {
              id: 'man-1',
              label: 'Nightly budget',
              account_id: 'acct:operator',
              max_total_ukex: 10_000_000,
              max_per_tx_ukex: 2_000_000,
              spent_ukex: 0,
              allowed_categories: ['research'],
              status: 'active',
              expires_at: '2099-01-01T00:00:00Z',
            },
          ],
          escrows: [],
          invariant: INVARIANT,
        });
      }
      if (url === '/api/v1/marketplace/products' && isGet(init)) {
        return jsonResponse({
          products: [
            { id: 'prod-1', title: 'Quorum primer', summary: 'Intro', category: 'research', producer_arm_id: 'arm-coral', base_price_ukex: 1_500_000, compute_tokens: 800 },
          ],
        });
      }
      if (url === '/api/v1/marketplace/products') return fail('A product with this title already exists.', 400);
      if (url === '/api/v1/marketplace/products/prod-1/access') {
        if (!accessShouldChallenge) return fail('Access backend down.');
        const quoted = priceRose ? 2_000_000 : 1_500_000;
        return jsonResponse(
          {
            x402_version: 1,
            error: { code: 'payment_required', message: 'Payment required' },
            accepts: [{ scheme: 'kex-exact', network: 'keyexchange-local', max_amount_required_ukex: quoted, pay_to: 'acct:arm-coral', resource: '/api/v1/marketplace/products/prod-1/access', nonce: priceRose ? 'n-rose-2' : 'n-err-1', expires_at: '2099-01-01T00:00:00Z' }],
          },
          402,
          { 'PAYMENT-REQUIRED': btoa('{"nonce":"n-err-1"}') },
        );
      }
      if (url === '/api/v1/marketplace/products/prod-1/purchase') return fail('Mandate limit exceeded.', 403);
      if (url === '/api/v1/ledger/transfer') return fail('Insufficient funds.', 400);
      if (url === '/api/v1/ledger/mandates') return fail('Mandate label already used.', 400);
      if (url === '/api/v1/ledger/mandates/man-1/revoke') return fail('Mandate is locked.');
      if (url === '/api/v1/ledger/verify') return fail('Verifier unavailable.');
      if (url === '/api/v1/ledger/anchor') return fail('Anchor signing failed.');
      return jsonResponse({});
    });
    const notify = vi.fn();
    render(<ExchangeView user={TEST_USER} arms={makeTestArms()} onRefreshStatus={vi.fn()} notify={notify} />);
    expect(await screen.findByText('Ledger busy.')).toBeTruthy();
    loadOk = true;
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(await screen.findByText('Quorum primer')).toBeTruthy();
    expect(screen.queryByText('Ledger busy.')).toBeNull();

    await userEvent.click(screen.getByRole('button', { name: 'Try x402 Access' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Access check failed', message: 'Access backend down.' })),
    );
    accessShouldChallenge = true;
    await userEvent.click(screen.getByRole('button', { name: 'Purchase & Open' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Purchase failed', message: 'Mandate limit exceeded.' })),
    );

    // If price increased above the displayed card price, Purchase & Open opens the 402 dialog instead of auto-charging.
    priceRose = true;
    await userEvent.click(screen.getByRole('button', { name: 'Purchase & Open' }));
    expect(await screen.findByText('HTTP 402 Payment Required (x402)')).toBeTruthy();
    expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Price updated' }));
    await userEvent.click(screen.getByRole('button', { name: 'Refresh Quote' }));
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    priceRose = false;

    // Publish: validation and server errors appear inside the dialog, which stays open.
    await userEvent.click(screen.getByRole('button', { name: 'Publish Product' }));
    const dialog = within(screen.getByRole('dialog', { name: 'Publish value-add product' }));
    fireEvent.submit(dialog.getByLabelText('Title').closest('form') as HTMLFormElement);
    expect(dialog.getByText('Provide a title, content, and valid positive KEX price.')).toBeTruthy();
    await userEvent.type(dialog.getByLabelText('Title'), 'Quorum primer');
    await userEvent.type(dialog.getByLabelText('Protected content'), 'Body');
    await userEvent.click(dialog.getByRole('button', { name: 'Sign & Publish' }));
    expect(await dialog.findByText('A product with this title already exists.')).toBeTruthy();
    await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog', { name: 'Publish value-add product' })).toBeNull();

    await userEvent.click(screen.getByRole('tab', { name: 'Wallets & Transfers' }));
    await userEvent.selectOptions(screen.getByLabelText('To account'), 'acct:arm-coral');
    await userEvent.click(screen.getByRole('button', { name: 'Post Transfer' }));
    expect(await screen.findByText('Insufficient funds.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'AP2 Mandates' }));
    await userEvent.type(screen.getByLabelText('Label'), 'Nightly budget');
    await userEvent.clear(screen.getByLabelText('Allowed categories (use * for all)'));
    await userEvent.click(screen.getByRole('button', { name: 'Sign & Create Mandate' }));
    expect(screen.getByText('Enter at least one allowed category (or * for all).')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Allowed categories (use * for all)'), '*');
    await userEvent.click(screen.getByRole('button', { name: 'Sign & Create Mandate' }));
    expect(await screen.findByText('Mandate label already used.')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Revoke' }));
    const confirm = within(screen.getByRole('dialog', { name: 'Revoke AP2 mandate?' }));
    await userEvent.click(confirm.getByRole('button', { name: 'Revoke mandate' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Revoke failed', message: 'Mandate is locked.' })),
    );
    await userEvent.click(confirm.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog', { name: 'Revoke AP2 mandate?' })).toBeNull();

    await userEvent.click(screen.getByRole('tab', { name: 'Journal & Proof' }));
    await userEvent.click(screen.getByRole('button', { name: 'Verify Ledger' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Verify failed', message: 'Verifier unavailable.' })),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Export Merkle Anchor' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Anchor export failed', message: 'Anchor signing failed.' })),
    );
  });

  it('MemoryView: reports failed loads, saves, searches, paging, and deletes', async () => {
    let loadOk = false;
    installFetchStub((url, init) => {
      if (url === '/api/v1/memory' && isGet(init)) {
        return loadOk ? jsonResponse({ items: [MEMORY_ITEM], stats: MEMORY_STATS }) : fail('Memory index offline.');
      }
      if (url === '/api/v1/memory') return fail('Working budget exhausted.', 400);
      if (url === '/api/v1/memory/search') return fail('Search index rebuilding.', 503);
      if (url === '/api/v1/memory/mem-1/page') return fail('Archive disk is full.');
      if (url === '/api/v1/memory/mem-1/delete') return fail('Item is referenced by a task.', 409);
      return jsonResponse({});
    });
    const notify = vi.fn();
    render(<MemoryView userRole="operator" onRefreshStatus={vi.fn()} notify={notify} />);
    expect(await screen.findByText('Memory index offline.')).toBeTruthy();
    loadOk = true;
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(await screen.findByText('Quorum policy')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Save Memory' }));
    expect(screen.getByText('Title and content are required.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Title'), 'New note');
    await userEvent.type(screen.getByLabelText('Content'), 'Body');
    await userEvent.click(screen.getByRole('button', { name: 'Save Memory' }));
    expect(await screen.findByText('Working budget exhausted.')).toBeTruthy();

    await userEvent.type(screen.getByLabelText('Search memories'), 'quorum');
    await userEvent.click(screen.getByLabelText('1-bit binary prefilter'));
    await userEvent.click(screen.getByRole('button', { name: 'Search' }));
    expect(await screen.findByText('Search index rebuilding.')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Page to Archival' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Could not page memory', message: 'Archive disk is full.' })),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Delete Quorum policy' }));
    const confirm = within(screen.getByRole('dialog', { name: 'Delete memory?' }));
    await userEvent.click(confirm.getByRole('button', { name: 'Delete memory' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Delete failed', message: 'Item is referenced by a task.' })),
    );
    await userEvent.click(confirm.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog', { name: 'Delete memory?' })).toBeNull();
    // The item is still listed because the delete did not happen.
    expect(screen.getByText('Quorum policy')).toBeTruthy();
  });

  it('SandboxView: rejects bad files and arguments and reports failed runs and uploads', async () => {
    let loadOk = false;
    let executeCalls = 0;
    installFetchStub((url) => {
      if (url === '/api/v1/sandbox/modules') {
        if (!loadOk) return fail('Module registry offline.');
        return jsonResponse({
          modules: [
            { id: 'octo-math', name: 'octo-math', description: 'Math', builtin: true, exports: [{ name: 'gcd', params: ['a: i32', 'b: i32'], results: ['i32'] }] },
          ],
          recent_runs: [],
        });
      }
      if (url === '/api/v1/sandbox/execute') {
        executeCalls += 1;
        return fail('Fuel limit exceeds the node maximum.', 400);
      }
      if (url === '/api/v1/sandbox/upload') return fail('Module requests host imports.', 400);
      return jsonResponse({});
    });
    const first = render(<SandboxView userRole="operator" onRefreshStatus={vi.fn()} notify={vi.fn()} />);
    expect(await screen.findByText('Module registry offline.')).toBeTruthy();
    first.unmount();

    loadOk = true;
    render(<SandboxView userRole="operator" onRefreshStatus={vi.fn()} notify={vi.fn()} />);
    const argA = await screen.findByLabelText('a: i32');
    await userEvent.clear(argA);
    await userEvent.type(argA, '1.5');
    await userEvent.click(screen.getByRole('button', { name: 'Run in Sandbox' }));
    expect(screen.getByText('Argument "1.5" must be an integer.')).toBeTruthy();
    await userEvent.clear(argA);
    await userEvent.type(argA, '99999999999999999999');
    await userEvent.click(screen.getByRole('button', { name: 'Run in Sandbox' }));
    expect(screen.getByText('Argument "99999999999999999999" is outside safe integer range.')).toBeTruthy();
    expect(executeCalls).toBe(0);
    await userEvent.clear(argA);
    await userEvent.type(argA, '12');
    fireEvent.change(screen.getByLabelText(/Fuel limit/), { target: { value: '9000' } });
    fireEvent.change(screen.getByLabelText(/Memory pages/), { target: { value: '8' } });
    expect(screen.getByText('(512 KiB)', { exact: false })).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Run in Sandbox' }));
    expect(await screen.findByText('Fuel limit exceeds the node maximum.')).toBeTruthy();
    expect(executeCalls).toBe(1);

    const fileInput = screen.getByLabelText('Upload Wasm file');
    const tooBig = new File([new Uint8Array(256 * 1024 + 1)], 'big.wasm');
    fireEvent.change(fileInput, { target: { files: [tooBig] } });
    expect(await screen.findByText(/maximum allowed is 256 KiB/)).toBeTruthy();

    const notWasm = fileWithBytes([1, 2, 3, 4, 5, 6, 7, 8], 'fake.wasm');
    fireEvent.change(fileInput, { target: { files: [notWasm] } });
    expect(await screen.findByText(/Not a valid WebAssembly binary/)).toBeTruthy();

    const unreadable = new File([new Uint8Array([0])], 'locked.wasm');
    Object.defineProperty(unreadable, 'arrayBuffer', { value: () => Promise.reject(new Error('denied')) });
    fireEvent.change(fileInput, { target: { files: [unreadable] } });
    expect(await screen.findByText('Could not read the selected file.')).toBeTruthy();

    // A valid module dropped on the drop zone is accepted, then the server rejects the upload.
    const good = fileWithBytes([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00], 'actor.wasm');
    const dropZone = screen.getByText('Drop a .wasm file or click to browse').closest('label') as HTMLElement;
    fireEvent.dragOver(dropZone);
    expect(dropZone.className).toContain('border-[var(--teal)]');
    fireEvent.dragLeave(dropZone);
    expect(dropZone.className).not.toContain('border-[var(--teal)]');
    fireEvent.drop(dropZone, { dataTransfer: { files: [good] } });
    expect(await screen.findByText('actor.wasm (8 B)')).toBeTruthy();
    expect((screen.getByLabelText('Module name') as HTMLInputElement).value).toBe('actor');
    await userEvent.click(screen.getByRole('button', { name: 'Upload & Validate' }));
    expect(await screen.findByText('Module requests host imports.')).toBeTruthy();
  });

  it('CodecsView: validates inputs and reports failed codec runs and history', async () => {
    let historyOk = false;
    installFetchStub((url) => {
      if (url === '/api/v1/codec/history') return historyOk ? jsonResponse({ history: [] }) : fail('History store offline.');
      if (url === '/api/v1/codec/toon/encode') return fail('Payload nests too deeply.', 400);
      if (url === '/api/v1/codec/toon/decode') return fail('Line 2: unexpected indent.', 400);
      if (url === '/api/v1/codec/graphlink/context-delta') return fail('Text is too large.', 400);
      if (url === '/api/v1/codec/graphlink/compress') return fail('Epsilon out of range.', 400);
      return jsonResponse({});
    });
    render(<CodecsView userRole="operator" notify={vi.fn()} />);
    expect(await screen.findByText('History store offline.')).toBeTruthy();
    historyOk = true;
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(await screen.findByText('No compression runs yet')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Decode TOON → JSON' }));
    expect(screen.getByText('Enter TOON text to decode back into JSON.')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('TOON output'), { target: { value: 'a: 1\n    b: 2' } });
    await userEvent.click(screen.getByRole('button', { name: 'Decode TOON → JSON' }));
    expect(await screen.findByText('Line 2: unexpected indent.')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Encode JSON → TOON' }));
    expect(await screen.findByText('Payload nests too deeply.')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('JSON (example input, editable)'), { target: { value: '{bad' } });
    await userEvent.click(screen.getByRole('button', { name: 'Encode JSON → TOON' }));
    expect(screen.getByText('Input is not valid JSON.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Graphlink v2' }));
    // Switching tabs clears the previous tab's error.
    expect(screen.queryByText('Input is not valid JSON.')).toBeNull();
    fireEvent.change(screen.getByLabelText('Epsilon threshold'), { target: { value: '0.05' } });
    expect(screen.getByText('0.050')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Compute Context Delta' }));
    expect(await screen.findByText('Text is too large.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Vector Delta' }));
    await userEvent.click(screen.getByRole('button', { name: '16-d sparse drift' }));
    fireEvent.change(screen.getByLabelText('Baseline vector (comma-separated or JSON array)'), { target: { value: '1, x' } });
    await userEvent.click(screen.getByRole('button', { name: 'Compress Vector Delta' }));
    expect(screen.getByText('Baseline vector: Invalid number "x".')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Baseline vector (comma-separated or JSON array)'), { target: { value: '1, 2' } });
    fireEvent.change(screen.getByLabelText('Current vector'), { target: { value: '' } });
    await userEvent.click(screen.getByRole('button', { name: 'Compress Vector Delta' }));
    expect(screen.getByText('Current vector: Enter comma-separated numbers or a JSON array.')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Current vector'), { target: { value: '1, 2, 3' } });
    await userEvent.click(screen.getByRole('button', { name: 'Compress Vector Delta' }));
    expect(screen.getByText('Vector lengths must match (2 vs 3).')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Current vector'), { target: { value: '1, 3' } });
    await userEvent.click(screen.getByRole('button', { name: 'Compress Vector Delta' }));
    expect(await screen.findByText('Epsilon out of range.')).toBeTruthy();
  });

  it('ProtocolsView: reports failed MCP, A2A, peer, mesh, and voice requests', async () => {
    class FailingWebSocket {
      static last: FailingWebSocket | null = null;
      onopen: (() => void) | null = null;
      onclose: (() => void) | null = null;
      onerror: (() => void) | null = null;
      onmessage: ((ev: { data: string }) => void) | null = null;
      constructor(public url: string) {
        FailingWebSocket.last = this;
      }
      send() {}
      close() {}
    }
    vi.stubGlobal('WebSocket', FailingWebSocket);
    let catalogOk = false;
    installFetchStub((url, init) => {
      if (url === '/api/v1/mcp/catalog') {
        return catalogOk
          ? jsonResponse({ tools: [{ name: 'octopai_bft_verify', description: 'Verify chain' }], resources: [], prompts: [] })
          : fail('MCP catalog unavailable.');
      }
      if (url === '/mcp') return fail('Tool timed out.', 504);
      if (url === '/api/v1/mcp/servers') return fail('URL must use https.', 400);
      if (url === '/.well-known/agent-card.json') return fail('Card unavailable.');
      if (url === '/a2a') return fail('A2A handler crashed.');
      if (url === '/api/v1/peers' && isGet(init)) {
        return jsonResponse({ peers: [{ id: 'peer-1', name: 'Beta', url: 'https://beta.example', status: 'online' }] });
      }
      if (url === '/api/v1/peers') return fail('Peer URL is not allowed.', 400);
      if (url === '/api/v1/peers/peer-1/probe') return fail('Peer probing is restricted to the default workspace.', 403);
      if (url.startsWith('/api/v1/mesh/events')) return fail('Invalid key expression.', 400);
      if (url === '/api/v1/mesh/publish') return fail('Key expression is reserved.', 400);
      if (url === '/api/v1/voice/probe') return fail('Voice loop disabled.', 503);
      return jsonResponse({});
    });
    const notify = vi.fn();
    const first = render(<ProtocolsView userRole="admin" notify={notify} />);
    expect(await screen.findByText('MCP catalog unavailable.')).toBeTruthy();
    first.unmount();

    catalogOk = true;
    render(<ProtocolsView userRole="admin" notify={notify} />);
    expect(await screen.findByText('Verify chain')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Arguments (JSON)'), { target: { value: '{bad' } });
    await userEvent.click(screen.getByRole('button', { name: 'Invoke Tool' }));
    expect(screen.getByText('Tool arguments must be valid JSON.')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Arguments (JSON)'), { target: { value: '{}' } });
    await userEvent.click(screen.getByRole('button', { name: 'Invoke Tool' }));
    expect(await screen.findByText('Tool timed out.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('MCP server name'), 'Docs');
    await userEvent.type(screen.getByLabelText('MCP server URL'), 'http://docs.example/mcp');
    await userEvent.click(screen.getByRole('button', { name: 'Add' }));
    expect(await screen.findByText('URL must use https.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'A2A 1.0 & Peers' }));
    expect(await screen.findByText('Beta')).toBeTruthy();
    expect(screen.getByText('Agent card unavailable')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Send message/send' }));
    expect(await screen.findByText('A2A handler crashed.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Peer name'), 'Gamma');
    await userEvent.type(screen.getByLabelText('Peer URL'), 'http://10.0.0.1');
    await userEvent.click(screen.getByRole('button', { name: 'Add' }));
    expect(await screen.findByText('Peer URL is not allowed.')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Probe' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(
        expect.objectContaining({ title: 'Probe failed: Beta', message: 'Peer probing is restricted to the default workspace.' }),
      ),
    );

    await userEvent.click(screen.getByRole('tab', { name: 'Mesh Pub/Sub' }));
    expect(await screen.findByText('Invalid key expression.')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('JSON payload'), { target: { value: '{bad' } });
    await userEvent.click(screen.getByRole('button', { name: 'Publish Event' }));
    expect(screen.getByText('Mesh payload must be valid JSON.')).toBeTruthy();
    fireEvent.change(screen.getByLabelText('JSON payload'), { target: { value: '{"ok":true}' } });
    await userEvent.click(screen.getByRole('button', { name: 'Publish Event' }));
    expect(await screen.findByText('Key expression is reserved.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Voice Loop (300 ms)' }));
    fireEvent.change(screen.getByLabelText('Reported STT (ms, optional)'), { target: { value: '80' } });
    await userEvent.click(screen.getByRole('button', { name: 'HTTP Probe' }));
    expect(await screen.findByText('Voice loop disabled.')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Connect WebSocket' }));
    expect(screen.getByRole('button', { name: 'Connecting…' })).toBeTruthy();
    act(() => {
      FailingWebSocket.last?.onerror?.();
    });
    expect(screen.getByText('Voice WebSocket could not connect.')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Connect WebSocket' })).toBeTruthy();
  });

  it('SettingsView: reports failed loads and saves and lets destructive dialogs be cancelled', async () => {
    let providersOk = false;
    installFetchStub((url, init) => {
      if (url === '/api/v1/providers' && isGet(init)) {
        return providersOk
          ? jsonResponse({ providers: [{ id: 'prov-1', name: 'Local Ollama', kind: 'openai_compat', base_url: 'http://127.0.0.1:11434/v1', model: 'llama3.2', has_api_key: false }] })
          : fail('Provider store offline.');
      }
      if (url === '/api/v1/providers') return fail('Base URL is not reachable from this node.', 400);
      if (url === '/api/v1/providers/prov-1/delete') return fail('Provider is the default for an arm.', 409);
      if (url === '/api/v1/auth/api-keys' && isGet(init)) return fail('Key store offline.');
      if (url === '/api/v1/auth/api-keys') return fail('Key limit reached.', 400);
      if (url === '/api/v1/auth/password') return fail('Current password is incorrect.', 400);
      if (url === '/api/v1/arms') return fail('An arm with this name already exists.', 409);
      if (url === '/api/v1/admin/users' && isGet(init)) return fail('User directory offline.');
      if (url === '/api/v1/admin/users') return fail('Username is taken.', 409);
      if (url === '/api/v1/audit') return jsonResponse({ entries: [] });
      return jsonResponse({});
    });
    const notify = vi.fn();
    const first = render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={notify} />);
    expect(await screen.findByText('Provider store offline.')).toBeTruthy();
    first.unmount();

    providersOk = true;
    render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={notify} />);
    expect(await screen.findByText('Local Ollama')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Name'), 'Remote');
    await userEvent.click(screen.getByRole('button', { name: 'Save Provider' }));
    expect(await screen.findByText('Base URL is not reachable from this node.')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Remove Local Ollama' }));
    const remove = within(screen.getByRole('dialog', { name: 'Remove provider?' }));
    await userEvent.click(remove.getByRole('button', { name: 'Remove' }));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(
        expect.objectContaining({ title: 'Remove failed', message: 'Provider is the default for an arm.' }),
      ),
    );
    // After the failure the dialog is usable again and can be cancelled.
    await userEvent.click(remove.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog', { name: 'Remove provider?' })).toBeNull();
    expect(screen.getByText('Local Ollama')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'API Keys' }));
    expect(await screen.findByText('Key store offline.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Key label'), 'CI');
    await userEvent.selectOptions(screen.getByLabelText('Role'), 'viewer');
    await userEvent.click(screen.getByRole('button', { name: 'Create API Key' }));
    expect(await screen.findByText('Key limit reached.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Account & Arms' }));
    await userEvent.type(screen.getByLabelText('Current password'), 'wrong password here');
    await userEvent.type(screen.getByLabelText('New password'), 'a much longer passphrase');
    await userEvent.click(screen.getByRole('button', { name: 'Update Password' }));
    expect(await screen.findByText('Current password is incorrect.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Name'), 'Kelp');
    await userEvent.click(screen.getByRole('button', { name: 'Register Arm' }));
    expect(await screen.findByText('An arm with this name already exists.')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Users & Audit' }));
    expect(await screen.findByText('User directory offline.')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('New username'), 'zed');
    await userEvent.type(screen.getByLabelText('New user password'), 'a much longer passphrase');
    await userEvent.selectOptions(screen.getByLabelText('New user role'), 'viewer');
    await userEvent.click(screen.getByRole('button', { name: 'Create User' }));
    expect(await screen.findByText('Username is taken.')).toBeTruthy();
  });

  it('shared dialogs: scroll the active command into view and keep Tab inside an empty dialog', async () => {
    const scrollSpy = vi.fn();
    const original = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = scrollSpy;
    try {
      const palette = render(
        <CommandPalette open theme="light" onClose={vi.fn()} onSelectView={vi.fn()} onToggleTheme={vi.fn()} onRefresh={vi.fn()} />,
      );
      const input = screen.getByLabelText('Search commands');
      fireEvent.keyDown(input, { key: 'ArrowDown' });
      expect(scrollSpy).toHaveBeenCalledWith({ block: 'nearest' });
      expect(scrollSpy.mock.instances[0]).toBe(screen.getAllByRole('option')[1]);
      palette.unmount();
    } finally {
      Element.prototype.scrollIntoView = original;
    }

    // A dialog with no controls except a disabled one: focus lands on the dialog itself and
    // Tab does not escape to the page behind it.
    const outside = document.createElement('button');
    document.body.appendChild(outside);
    render(
      <Modal open title="Working" onClose={vi.fn()}>
        <p>Please wait.</p>
      </Modal>,
    );
    const dialog = screen.getByRole('dialog', { name: 'Working' });
    const close = within(dialog).getByLabelText('Close dialog');
    expect(document.activeElement).toBe(close);
    await userEvent.tab();
    expect(document.activeElement).toBe(close);
    outside.focus();
    await userEvent.tab({ shift: true });
    expect(dialog.contains(document.activeElement)).toBe(true);
    outside.remove();
  });

  it('ErrorBoundary: shows the crash message and reloads on request', async () => {
    const reload = vi.fn();
    Object.defineProperty(window, 'location', { configurable: true, value: { ...window.location, reload } });
    vi.spyOn(console, 'error').mockImplementation(() => {});
    function Boom(): never {
      throw new Error('Cannot read stage timings');
    }
    render(
      <ErrorBoundary>
        <Boom />
      </ErrorBoundary>,
    );
    expect(screen.getByRole('alert').textContent).toContain('Cannot read stage timings');
    await userEvent.click(screen.getByRole('button', { name: 'Reload Studio' }));
    expect(reload).toHaveBeenCalledTimes(1);
  });
});
