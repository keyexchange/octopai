// OctopAI v1.1.1 — Regression tests for the 1.1.1 fixes (each fails without its fix)
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { AuthScreen } from '../components/AuthScreen';
import { CommandPalette } from '../components/CommandPalette';
import { FabricMap } from '../components/FabricMap';
import { Drawer } from '../components/Modal';
import { CopyButton, LoadingBlock } from '../components/Primitives';
import { clearCsrfToken, setCsrfToken } from '../lib/api';
import { formatKexCompact, formatPct } from '../lib/format';
import { PROVIDER_KINDS } from '../lib/presets';
import { parseSseEvent } from '../lib/sse';
import type { TaskRecord } from '../lib/types';
import { CodecsView } from '../views/CodecsView';
import { ExchangeView } from '../views/ExchangeView';
import { MemoryView } from '../views/MemoryView';
import { ProtocolsView } from '../views/ProtocolsView';
import { RouterView } from '../views/RouterView';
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

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

const LEDGER_INVARIANT = {
  balanced: true,
  chain_valid: true,
  total_debits_ukex: '0',
  total_credits_ukex: '0',
  entries_count: 0,
  head_hash: 'blake3:head',
};

describe('1.1.1 regression suite', () => {
  beforeEach(() => {
    clearCsrfToken();
    setCsrfToken('a'.repeat(64));
  });

  it('shows prices and costs exactly instead of cutting them to two decimals', () => {
    // 0.019999 KEX used to display as "0.01 KEX" (half the real charge).
    expect(formatKexCompact(19_999)).toBe('0.019999 KEX');
    expect(formatKexCompact(12_500)).toBe('0.0125 KEX');
    expect(formatKexCompact(1_575_000)).toBe('1.575 KEX');
    expect(formatKexCompact('-19999')).toBe('-0.019999 KEX');
    // Whole and two-decimal amounts keep the familiar two-decimal form.
    expect(formatKexCompact(1_500_000)).toBe('1.50 KEX');
    expect(formatKexCompact(100_000)).toBe('0.10 KEX');
    expect(formatKexCompact(25_000_000)).toBe('25.00 KEX');
    expect(formatKexCompact(1200)).toBe('0.0012 KEX');
  });

  it('never prints a negative zero percentage', () => {
    expect(formatPct(-0.04)).toBe('0.0%');
    expect(formatPct(-0.004, 2)).toBe('0.00%');
    expect(formatPct(-0.06)).toBe('-0.1%');
    expect(formatPct(41.56)).toBe('41.6%');
  });

  it('lets only the top dialog react to Escape and Tab when a palette is open over a drawer', async () => {
    const drawerClose = vi.fn();
    const paletteClose = vi.fn();
    const ui = (paletteOpen: boolean) => (
      <>
        <Drawer open title="Live activity" onClose={drawerClose}>
          <button type="button">Inside drawer</button>
        </Drawer>
        <CommandPalette
          open={paletteOpen}
          theme="dark"
          onClose={paletteClose}
          onSelectView={vi.fn()}
          onToggleTheme={vi.fn()}
          onRefresh={vi.fn()}
        />
      </>
    );
    const { rerender } = render(ui(true));
    const palette = screen.getByRole('dialog', { name: 'Quick command palette' });
    const input = screen.getByLabelText('Search commands');
    await waitFor(() => expect(document.activeElement).toBe(input));

    // Tab stays inside the palette; it used to jump to the drawer's Close button behind it.
    await userEvent.tab();
    expect(palette.contains(document.activeElement)).toBe(true);
    await userEvent.tab({ shift: true });
    expect(palette.contains(document.activeElement)).toBe(true);

    // Escape closes one layer, not both.
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(paletteClose).toHaveBeenCalledTimes(1);
    expect(drawerClose).not.toHaveBeenCalled();

    // Once the palette is gone the drawer is on top again and handles Escape itself.
    rerender(ui(false));
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(drawerClose).toHaveBeenCalledTimes(1);
    expect(paletteClose).toHaveBeenCalledTimes(1);
  });

  it('exposes the command palette as a combobox with a listbox and a tracked active option', async () => {
    const onSelectView = vi.fn();
    const onClose = vi.fn();
    render(
      <CommandPalette
        open
        theme="dark"
        onClose={onClose}
        onSelectView={onSelectView}
        onToggleTheme={vi.fn()}
        onRefresh={vi.fn()}
      />,
    );
    const input = screen.getByRole('combobox', { name: 'Search commands' });
    const listbox = screen.getByRole('listbox', { name: 'Commands' });
    expect(input.getAttribute('aria-controls')).toBe(listbox.id);
    expect(input.getAttribute('aria-expanded')).toBe('true');
    const options = within(listbox).getAllByRole('option');
    expect(options.length).toBe(12);
    expect(options.every((o) => o.getAttribute('tabindex') === '-1')).toBe(true);
    expect(input.getAttribute('aria-activedescendant')).toBe(options[0].id);
    expect(options[0].getAttribute('aria-selected')).toBe('true');

    fireEvent.keyDown(input, { key: 'ArrowDown' });
    expect(input.getAttribute('aria-activedescendant')).toBe(options[1].id);
    expect(options[1].getAttribute('aria-selected')).toBe('true');
    expect(options[0].getAttribute('aria-selected')).toBe('false');
    fireEvent.keyDown(input, { key: 'ArrowUp' });
    fireEvent.keyDown(input, { key: 'ArrowUp' });
    expect(input.getAttribute('aria-activedescendant')).toBe(options[11].id);

    fireEvent.keyDown(input, { key: 'ArrowDown' });
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(onSelectView).toHaveBeenCalledWith('router');
    expect(onClose).toHaveBeenCalledTimes(1);

    // With no match there is no listbox at all, the combobox reports itself collapsed, and
    // the message is announced as a status.
    await userEvent.type(input, 'zzzz');
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(screen.queryAllByRole('option').length).toBe(0);
    expect(input.getAttribute('aria-expanded')).toBe('false');
    expect(input.getAttribute('aria-controls')).toBeNull();
    expect(screen.getByRole('status').textContent).toContain('No matching workspaces or actions.');
    expect(input.getAttribute('aria-activedescendant')).toBeNull();
  });

  it('gives tab lists one tab stop, arrow-key movement, and a labelled panel', async () => {
    const fetchStub = installFetchStub((url) => {
      if (url === '/api/v1/codec/history') return jsonResponse({ history: [] });
      return jsonResponse({});
    });
    render(<CodecsView userRole="operator" notify={vi.fn()} />);
    await waitFor(() => expect(fetchStub).toHaveBeenCalledWith('/api/v1/codec/history', expect.anything()));
    const toonTab = screen.getByRole('tab', { name: 'TOON Studio' });
    const glTab = screen.getByRole('tab', { name: 'Graphlink v2' });
    expect(screen.getByRole('tablist', { name: 'Codec' })).toBeTruthy();
    expect(toonTab.getAttribute('tabindex')).toBe('0');
    expect(glTab.getAttribute('tabindex')).toBe('-1');
    const toonPanel = screen.getByRole('tabpanel', { name: 'TOON Studio' });
    expect(toonTab.getAttribute('aria-controls')).toBe(toonPanel.id);

    toonTab.focus();
    fireEvent.keyDown(toonTab, { key: 'ArrowRight' });
    expect(glTab.getAttribute('aria-selected')).toBe('true');
    expect(glTab.getAttribute('tabindex')).toBe('0');
    expect(document.activeElement).toBe(glTab);
    expect(screen.getByRole('tabpanel', { name: 'Graphlink v2' })).toBeTruthy();
    // The nested Graphlink tab list has its own panel.
    expect(screen.getByRole('tabpanel', { name: 'Context Delta' })).toBeTruthy();
    fireEvent.keyDown(screen.getByRole('tab', { name: 'Context Delta' }), { key: 'End' });
    expect(screen.getByRole('tabpanel', { name: 'Vector Delta' })).toBeTruthy();

    // Wraps left from the first tab, and Home returns to it.
    fireEvent.keyDown(glTab, { key: 'ArrowRight' });
    expect(toonTab.getAttribute('aria-selected')).toBe('true');
    fireEvent.keyDown(toonTab, { key: 'ArrowLeft' });
    expect(glTab.getAttribute('aria-selected')).toBe('true');
    fireEvent.keyDown(glTab, { key: 'Home' });
    expect(toonTab.getAttribute('aria-selected')).toBe('true');
    // Other keys leave the selection alone.
    fireEvent.keyDown(toonTab, { key: 'a' });
    expect(toonTab.getAttribute('aria-selected')).toBe('true');
    await act(async () => {
      await Promise.resolve();
    });
  });

  it('marks toggle buttons as pressed or not for screen readers', async () => {
    const fetchStub = installFetchStub((url) => {
      if (url === '/api/v1/codec/history') return jsonResponse({ history: [] });
      if (url === '/api/v1/memory') {
        return jsonResponse({
          items: [],
          stats: {
            working_count: 0,
            semantic_count: 0,
            archival_count: 0,
            working_tokens: 0,
            working_budget_tokens: 1000,
            archival_saved_bytes: 0,
            qdrant_bridge: 'not_configured',
          },
        });
      }
      return jsonResponse({});
    });
    const codecs = render(<CodecsView userRole="operator" notify={vi.fn()} />);
    await waitFor(() => expect(fetchStub).toHaveBeenCalledWith('/api/v1/codec/history', expect.anything()));
    await userEvent.click(screen.getByRole('tab', { name: 'Graphlink v2' }));
    const modes = within(screen.getByRole('group', { name: 'Delta precision' }));
    expect(modes.getByRole('button', { name: 'i8' }).getAttribute('aria-pressed')).toBe('true');
    expect(modes.getByRole('button', { name: 'f32' }).getAttribute('aria-pressed')).toBe('false');
    await userEvent.click(modes.getByRole('button', { name: 'f32' }));
    expect(modes.getByRole('button', { name: 'f32' }).getAttribute('aria-pressed')).toBe('true');
    expect(modes.getByRole('button', { name: 'i8' }).getAttribute('aria-pressed')).toBe('false');
    codecs.unmount();

    render(<MemoryView userRole="viewer" onRefreshStatus={vi.fn()} notify={vi.fn()} />);
    const archival = await screen.findByRole('button', { name: 'Archival' });
    expect(archival.getAttribute('aria-pressed')).toBe('true');
    await userEvent.click(archival);
    expect(archival.getAttribute('aria-pressed')).toBe('false');
    // The list section now has a heading, and viewers are told why Save is disabled.
    expect(screen.getByRole('heading', { level: 2, name: 'Search and stored memories' })).toBeTruthy();
    expect(screen.getByText('Requires agent, operator, or admin role.')).toBeTruthy();
  });

  it('tells users outside the default workspace that tasks run on the local kernel', async () => {
    installFetchStub((url) => {
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [], total: 0 });
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [], invariant: LEDGER_INVARIANT });
      }
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      return jsonResponse({});
    });
    const routerProps = {
      userRole: 'operator' as const,
      onPulseArm: vi.fn(),
      onMoodFlash: vi.fn(),
      onRefreshStatus: vi.fn(),
      notify: vi.fn(),
    };
    const tenant = render(<RouterView {...routerProps} workspaceId="ws_7f3a" />);
    const select = await screen.findByLabelText('Model provider (optional)');
    expect(within(select).getByRole('option', { name: 'Built-in local kernel' })).toBeTruthy();
    expect(within(select).queryByRole('option', { name: /Arm default/ })).toBeNull();
    const note = screen.getByText(/can only be used from the default\s+workspace/);
    expect(select.getAttribute('aria-describedby')).toBe(note.id);
    tenant.unmount();

    const home = render(<RouterView {...routerProps} workspaceId="ws_default" />);
    const homeSelect = await screen.findByLabelText('Model provider (optional)');
    expect(
      within(homeSelect).getByRole('option', { name: 'Arm default (or local kernel if unset)' }),
    ).toBeTruthy();
    expect(screen.queryByText(/can only be used from the default\s+workspace/)).toBeNull();
    expect(homeSelect.getAttribute('aria-describedby')).toBeNull();
    home.unmount();

    render(
      <SettingsView
        user={{ ...TEST_USER, role: 'operator', workspace_id: 'ws_7f3a' }}
        status={TEST_STATUS}
        onRefreshAll={vi.fn()}
        notify={vi.fn()}
      />,
    );
    const settingsNote = await screen.findByRole('note');
    expect(settingsNote.textContent).toContain('can only be used from the default workspace');
    // The generic "Not configured" empty state would wrongly suggest adding a provider helps.
    expect(screen.queryByText('Not configured')).toBeNull();
  });

  it('sends one request when a Settings form or confirm button is activated twice', async () => {
    const createGate = deferred<Response>();
    const revokeGate = deferred<Response>();
    let createCalls = 0;
    let revokeCalls = 0;
    installFetchStub((url, init) => {
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/auth/api-keys' && init?.method === 'POST') {
        createCalls += 1;
        return createGate.promise;
      }
      if (url === '/api/v1/auth/api-keys') {
        return jsonResponse({
          api_keys: [{ id: 'key-1', label: 'CI', prefix: 'oct_ab', role: 'agent', created_at: '2026-12-16T03:00:00Z' }],
        });
      }
      if (url === '/api/v1/auth/api-keys/key-1/revoke') {
        revokeCalls += 1;
        return revokeGate.promise;
      }
      return jsonResponse({});
    });
    const notify = vi.fn();
    render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={notify} />);
    await userEvent.click(screen.getByRole('tab', { name: 'API Keys' }));
    await userEvent.type(screen.getByLabelText('Key label'), 'Deploy bot');
    const createBtn = screen.getByRole('button', { name: 'Create API Key' });
    const form = createBtn.closest('form') as HTMLFormElement;
    fireEvent.submit(form);
    fireEvent.submit(form);
    await waitFor(() => expect(createCalls).toBe(1));
    expect((createBtn as HTMLButtonElement).disabled).toBe(true);
    await act(async () => {
      createGate.resolve(jsonResponse({ api_key: { id: 'key-2', key: 'oct_secret_once' } }));
    });
    expect(await screen.findByText('oct_secret_once')).toBeTruthy();
    expect(createCalls).toBe(1);
    await waitFor(() => expect((createBtn as HTMLButtonElement).disabled).toBe(false));

    // Destructive confirm: two clicks, one revoke request, and the dialog shows it is working.
    await userEvent.click(await screen.findByRole('button', { name: 'Revoke' }));
    const confirm = within(screen.getByRole('dialog', { name: 'Revoke API key?' })).getByRole('button', {
      name: 'Revoke key',
    });
    fireEvent.click(confirm);
    fireEvent.click(confirm);
    await waitFor(() => expect(revokeCalls).toBe(1));
    expect(screen.getByRole('button', { name: 'Working…' })).toBeTruthy();
    await act(async () => {
      revokeGate.resolve(jsonResponse({ ok: true }));
    });
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'API key revoked' })));
    expect(revokeCalls).toBe(1);
  });

  it('says that a password change revokes API keys, before and after the change', async () => {
    let keyListCalls = 0;
    let passwordBody: unknown = null;
    installFetchStub((url, init) => {
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/auth/api-keys') {
        keyListCalls += 1;
        return jsonResponse({ keys: [] });
      }
      if (url === '/api/v1/auth/password' && init?.method === 'POST') {
        passwordBody = JSON.parse(String(init.body));
        return jsonResponse({ user: TEST_USER, csrf_token: 'c'.repeat(64) });
      }
      return jsonResponse({});
    });
    const notify = vi.fn();
    render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={notify} />);
    await userEvent.click(screen.getByRole('tab', { name: 'Account & Arms' }));
    expect(
      screen.getByText('Changing your password signs out your other sessions and revokes all of your API keys.'),
    ).toBeTruthy();

    await userEvent.type(screen.getByLabelText('Current password'), 'Old-Reef-Password-1');
    await userEvent.type(screen.getByLabelText('New password'), 'New-Reef-Password-2');
    await userEvent.click(screen.getByRole('button', { name: 'Update Password' }));

    await waitFor(() => expect(notify).toHaveBeenCalledTimes(1));
    expect(passwordBody).toEqual({ current_password: 'Old-Reef-Password-1', new_password: 'New-Reef-Password-2' });
    expect(notify.mock.calls[0][0].title).toBe('Password updated');
    expect(notify.mock.calls[0][0].message).toContain('your API keys were revoked');
    // The key list is read again so revoked keys are not shown as usable.
    await waitFor(() => expect(keyListCalls).toBe(1));
  });

  it('labels the user list as node-wide and the model field by what the adapter needs', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/admin/users') return jsonResponse({ users: [TEST_USER] });
      if (url === '/api/v1/audit') return jsonResponse({ entries: [] });
      return jsonResponse({});
    });
    render(<SettingsView user={TEST_USER} status={null} onRefreshAll={vi.fn()} notify={vi.fn()} />);
    expect(await screen.findByLabelText('Model (needed to run tasks)')).toBeTruthy();
    await userEvent.selectOptions(screen.getByLabelText('Adapter'), 'qdrant');
    expect(screen.getByLabelText('Collection (optional)')).toBeTruthy();
    expect(screen.getByText('Registration only for now; live vector sync is planned.')).toBeTruthy();
    for (const kind of PROVIDER_KINDS) {
      expect(kind.hint).not.toMatch(/v\d+\.\d+\.\d+/);
    }
    await userEvent.click(screen.getByRole('tab', { name: 'Users & Audit' }));
    expect(await screen.findByRole('heading', { name: 'Users on this node' })).toBeTruthy();
    expect(screen.queryByText('Workspace users')).toBeNull();
    // With no live status the About tab shows the product name, not a made-up version.
    await userEvent.click(screen.getByRole('tab', { name: 'About' }));
    expect(screen.getByRole('heading', { name: 'OctopAI' })).toBeTruthy();
  });

  it('shows a version on the sign-in screen only when the node reported one', () => {
    const props = {
      statusError: null,
      setupRequired: false,
      theme: 'dark' as const,
      onToggleTheme: vi.fn(),
      onRetryStatus: vi.fn(),
      onAuthenticated: vi.fn(),
    };
    const offline = render(<AuthScreen {...props} status={null} />);
    expect(screen.getByText('OctopAI')).toBeTruthy();
    expect(screen.queryByText(/OctopAI v\d/)).toBeNull();
    // The page has a main landmark and the form is the panel of the selected tab.
    expect(screen.getByRole('main')).toBeTruthy();
    const signInPanel = screen.getByRole('tabpanel', { name: 'Sign In' });
    expect(signInPanel.tagName).toBe('DIV');
    expect(signInPanel.querySelector('form')).not.toBeNull();
    expect(document.querySelector('form[role]')).toBeNull();
    fireEvent.keyDown(screen.getByRole('tab', { name: 'Sign In' }), { key: 'ArrowRight' });
    expect(screen.getByRole('tabpanel', { name: 'Create Workspace' })).toBeTruthy();
    offline.unmount();

    render(<AuthScreen {...props} status={{ ...TEST_STATUS, version: '9.8.7' }} />);
    expect(screen.getByText('OctopAI v9.8.7')).toBeTruthy();
  });

  it('keeps the newly dispatched task on screen when an older history lookup answers late', async () => {
    const oldLookup = deferred<Response>();
    const oldTask: TaskRecord = { ...TEST_TASK, id: 'task-old', selected_arm_name: 'Vega' };
    const newTask: TaskRecord = { ...TEST_TASK, id: 'task-new', selected_arm_name: 'Nori' };
    installFetchStub((url) => {
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [oldTask], total: 1 });
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [], invariant: LEDGER_INVARIANT });
      }
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/tasks/task-old') return oldLookup.promise;
      if (url === '/api/v1/tasks/route') {
        return jsonResponse({ task: newTask, settlement: null, candidates: [], bft: null });
      }
      return jsonResponse({});
    });
    render(
      <RouterView
        userRole="operator"
        onPulseArm={vi.fn()}
        onMoodFlash={vi.fn()}
        onRefreshStatus={vi.fn()}
        notify={vi.fn()}
      />,
    );
    const row = (await screen.findByText('Vega')).closest('tr') as HTMLElement;
    fireEvent.click(row);
    await userEvent.type(screen.getByLabelText('Prompt'), 'Summarize quorum rules');
    await userEvent.click(screen.getByRole('button', { name: 'Route & Execute Task' }));
    expect(await screen.findByText(/^task-new ·/)).toBeTruthy();

    await act(async () => {
      oldLookup.resolve(jsonResponse({ task: oldTask, candidates: [] }));
    });
    expect(screen.getByText(/^task-new ·/)).toBeTruthy();
    expect(screen.queryByText(/^task-old ·/)).toBeNull();
  });

  it('does not call a task with no recorded engine an external provider', async () => {
    const bare = { id: 'task-bare', status: 'interrupted', cost_ukex: 0, error: 'Node restarted mid-task.' };
    installFetchStub((url) => {
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [bare], total: 1 });
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [], invariant: LEDGER_INVARIANT });
      }
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/tasks/task-bare') return jsonResponse({ task: bare, candidates: [] });
      return jsonResponse({});
    });
    render(
      <RouterView
        userRole="viewer"
        onPulseArm={vi.fn()}
        onMoodFlash={vi.fn()}
        onRefreshStatus={vi.fn()}
        notify={vi.fn()}
      />,
    );
    const row = (await screen.findByText('interrupted')).closest('tr') as HTMLElement;
    fireEvent.click(row);
    expect(await screen.findByText('Engine not recorded')).toBeTruthy();
    expect(screen.queryByText(/External provider/)).toBeNull();
    expect(screen.getByText('Node restarted mid-task.')).toBeTruthy();
  });

  it('submits the account the transfer form shows, and refuses a transfer to the same account', async () => {
    const transfers: Array<Record<string, unknown>> = [];
    installFetchStub((url, init) => {
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({
          // No arm wallets in this list: the old default "to" account (acct:arm-coral) is absent.
          accounts: [
            { id: 'acct:operator', kind: 'operator', balance_ukex: 100_000_000 },
            { id: 'acct:user-zed', kind: 'user', balance_ukex: 5_000_000 },
          ],
          entries: [],
          mandates: [],
          escrows: [],
          invariant: LEDGER_INVARIANT,
        });
      }
      if (url === '/api/v1/marketplace/products') return jsonResponse({ products: [] });
      if (url === '/api/v1/ledger/transfer') {
        const body = JSON.parse(String(init?.body)) as Record<string, unknown>;
        transfers.push(body);
        return jsonResponse({ entry: { id: 'e1', amount_ukex: body.amount_ukex } });
      }
      return jsonResponse({});
    });
    const notify = vi.fn();
    render(<ExchangeView user={TEST_USER} arms={makeTestArms()} onRefreshStatus={vi.fn()} notify={notify} />);
    await userEvent.click(await screen.findByRole('tab', { name: 'Wallets & Transfers' }));
    const from = screen.getByLabelText('From account') as HTMLSelectElement;
    const to = screen.getByLabelText('To account') as HTMLSelectElement;
    // Both pickers hold an account that is really in the list.
    expect(from.value).toBe('acct:operator');
    expect(to.value).toBe('acct:operator');

    await userEvent.click(screen.getByRole('button', { name: 'Post Transfer' }));
    expect(screen.getByText(/Choose two different accounts/)).toBeTruthy();
    expect(transfers.length).toBe(0);

    await userEvent.selectOptions(to, 'acct:user-zed');
    await userEvent.click(screen.getByRole('button', { name: 'Post Transfer' }));
    await waitFor(() => expect(transfers.length).toBe(1));
    expect(transfers[0].from_account).toBe('acct:operator');
    expect(transfers[0].to_account).toBe('acct:user-zed');
    expect(transfers[0].amount_ukex).toBe(1_000_000);
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith(
        expect.objectContaining({ title: 'Transfer settled', message: '1.00 KEX from acct:operator to acct:user-zed' }),
      ),
    );
    // The marketplace tab has a heading above its product cards.
    await userEvent.click(screen.getByRole('tab', { name: 'Marketplace' }));
    expect(screen.getByRole('heading', { level: 2, name: 'Marketplace products' })).toBeTruthy();
  });

  it('marks chosen parent products as pressed in the publish dialog', async () => {
    installFetchStub((url) => {
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [], invariant: LEDGER_INVARIANT });
      }
      if (url === '/api/v1/marketplace/products') {
        return jsonResponse({
          products: [
            {
              id: 'prod-1',
              title: 'Quorum primer',
              summary: 'Intro',
              category: 'research',
              producer_arm_id: 'arm-coral',
              base_price_ukex: 1_575_000,
              compute_tokens: 800,
            },
          ],
        });
      }
      return jsonResponse({});
    });
    render(<ExchangeView user={TEST_USER} arms={makeTestArms()} onRefreshStatus={vi.fn()} notify={vi.fn()} />);
    // The card shows the exact price, not a truncated 1.57 KEX.
    expect(await screen.findByText('1.575 KEX')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Publish Product' }));
    const dialog = within(screen.getByRole('dialog', { name: 'Publish value-add product' }));
    const parent = dialog.getByRole('button', { name: 'Quorum primer' });
    expect(parent.getAttribute('aria-pressed')).toBe('false');
    await userEvent.click(parent);
    expect(parent.getAttribute('aria-pressed')).toBe('true');
  });

  it('drops a memory search reply that arrives after the query was cleared', async () => {
    const searchGate = deferred<Response>();
    installFetchStub((url) => {
      if (url === '/api/v1/memory') {
        return jsonResponse({
          items: [],
          stats: {
            working_count: 0,
            semantic_count: 0,
            archival_count: 0,
            working_tokens: 0,
            working_budget_tokens: 1000,
            archival_saved_bytes: 0,
            qdrant_bridge: 'not_configured',
          },
        });
      }
      if (url === '/api/v1/memory/search') return searchGate.promise;
      return jsonResponse({});
    });
    render(<MemoryView userRole="operator" onRefreshStatus={vi.fn()} notify={vi.fn()} />);
    const box = await screen.findByLabelText('Search memories');
    await userEvent.type(box, 'quorum');
    await userEvent.click(screen.getByRole('button', { name: 'Search' }));
    await userEvent.clear(box);
    await act(async () => {
      searchGate.resolve(
        jsonResponse({
          results: [
            {
              item: { id: 'm1', title: 'Late hit', content: 'x', tier: 'working', tags: [], salience: 0.5, created_at: '2026-12-16T03:00:00Z' },
              score: 0.9,
              cosine: 0.9,
              lexical: 0.5,
              hamming_similarity: 0.7,
            },
          ],
          candidates_scanned: 1,
          elapsed_us: 10,
        }),
      );
    });
    expect(screen.queryByText('Late hit')).toBeNull();
    expect(screen.getByText('No memories stored yet')).toBeTruthy();
  });

  it('reports a failed peer list instead of saying no peers are configured', async () => {
    installFetchStub((url, init) => {
      if (url === '/api/v1/mcp/catalog') return jsonResponse({ tools: [], resources: [], prompts: [] });
      if (url === '/.well-known/agent-card.json') return jsonResponse({ name: 'OctopAI' });
      if (url === '/api/v1/peers' && (!init?.method || init.method === 'GET')) {
        return jsonResponse({ error: { code: 'internal_error', message: 'Peer table is locked.' } }, 500);
      }
      return jsonResponse({});
    });
    render(<ProtocolsView userRole="admin" notify={vi.fn()} />);
    await userEvent.click(screen.getByRole('tab', { name: 'A2A 1.0 & Peers' }));
    expect(await screen.findByText('Peer table is locked.')).toBeTruthy();
    expect(screen.queryByText('No federated peers configured yet.')).toBeNull();
    expect(screen.getByRole('button', { name: 'Retry' })).toBeTruthy();
  });

  it('recovers when browser speech input refuses to start', async () => {
    class BlockedRecognition {
      lang = '';
      interimResults = false;
      onresult = null;
      onerror = null;
      onend = null;
      start() {
        throw new Error('not-allowed');
      }
      stop() {}
    }
    vi.stubGlobal('SpeechRecognition', BlockedRecognition);
    (window as unknown as { SpeechRecognition: unknown }).SpeechRecognition = BlockedRecognition;
    installFetchStub((url) => {
      if (url === '/api/v1/mcp/catalog') return jsonResponse({ tools: [], resources: [], prompts: [] });
      return jsonResponse({});
    });
    try {
      render(<ProtocolsView userRole="operator" notify={vi.fn()} />);
      await userEvent.click(screen.getByRole('tab', { name: 'Voice Loop (300 ms)' }));
      await userEvent.click(screen.getByRole('button', { name: 'Speak' }));
      expect(screen.getByText(/Speech input could not start/)).toBeTruthy();
      // The button is usable again rather than stuck on "Listening…".
      const speak = screen.getByRole('button', { name: 'Speak' }) as HTMLButtonElement;
      expect(speak.disabled).toBe(false);
    } finally {
      delete (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition;
    }
  });

  it('announces copy results and loading states to assistive technology', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    render(
      <>
        <CopyButton text="did:key:abc" label="Copy DID" />
        <LoadingBlock label="Loading ledger…" />
      </>,
    );
    expect(screen.getByRole('status').textContent).toBe('Loading ledger…');
    const btn = screen.getByRole('button', { name: 'Copy DID' });
    await userEvent.click(btn);
    expect(writeText).toHaveBeenCalledWith('did:key:abc');
    expect(btn.getAttribute('aria-label')).toBe('Copied');

    writeText.mockRejectedValueOnce(new Error('blocked'));
    await userEvent.click(btn);
    expect(btn.getAttribute('aria-label')).toBe('Copy unavailable');
  });

  it('sizes the centre label of the fabric map to its text', () => {
    const { container } = render(
      <FabricMap
        arms={makeTestArms()}
        quorum={TEST_QUORUM}
        mood="alert"
        activeArmIds={new Set()}
        selectedArmId={null}
        onSelectArm={vi.fn()}
      />,
    );
    const label = 'Otti · 8/8 · Attention needed';
    const text = Array.from(container.querySelectorAll('text')).find((t) => t.textContent === label);
    expect(text).toBeTruthy();
    const pill = text?.parentElement?.querySelector('rect');
    const width = Number(pill?.getAttribute('width'));
    // 29 characters at about 6 px each do not fit the old fixed 128 px pill.
    expect(width).toBeGreaterThanOrEqual(label.length * 6);
    expect(Number(pill?.getAttribute('x'))).toBe(-width / 2);
    expect(screen.getByRole('group', { name: 'Interactive cognitive fabric map' })).toBeTruthy();
  });

  it('summarises real server event envelopes, including slashes and purchases without amounts', () => {
    // Shapes as emitted by the node: { seq, id, key_expr, event_type, payload, created_at }.
    const slash = parseSseEvent(
      'bft',
      JSON.stringify({
        seq: 7,
        id: 'ev-7',
        key_expr: 'octopai/local/bft/slash/arm-kuro',
        event_type: 'bft',
        payload: {
          kind: 'slash',
          validator_id: 'arm-kuro',
          validator_name: 'Kuro',
          height: 4,
          slashed_ukex: 2_500_000,
          reason: 'equivocation',
        },
        created_at: '2026-12-16T03:00:00Z',
      }),
    );
    expect(slash.summary).toBe('Slashed Kuro for 2.50 KEX (equivocation)');
    expect(slash.armId).toBe('arm-kuro');

    const slashNoAmount = parseSseEvent('bft', JSON.stringify({ payload: { kind: 'slash', arm_id: 'arm-vega' } }));
    expect(slashNoAmount.summary).toBe('Slashed arm-vega');
    expect(slashNoAmount.armId).toBe('arm-vega');

    const refused = parseSseEvent('bft', JSON.stringify({ payload: { height: 9, committed: false } }));
    expect(refused.summary).toBe('BFT #9 refused (no quorum)');

    const purchase = parseSseEvent(
      'ledger',
      JSON.stringify({ payload: { product_id: 'p1', title: 'Quorum primer', buyer: 'acct:operator', amount_ukex: 1_575_000 } }),
    );
    expect(purchase.summary).toBe('acct:operator purchased Quorum primer (1.575 KEX)');
    const purchaseNoAmount = parseSseEvent('ledger', JSON.stringify({ payload: { title: 'Quorum primer', buyer: 'acct:operator' } }));
    expect(purchaseNoAmount.summary).toBe('acct:operator purchased Quorum primer');

    const transfer = parseSseEvent(
      'ledger',
      JSON.stringify({ payload: { entry_id: 'e1', from: 'acct:operator', to: 'acct:arm-coral', amount_ukex: 10 } }),
    );
    expect(transfer.summary).toBe('acct:operator → acct:arm-coral · entry posted');

    const meshInner = parseSseEvent('mesh', JSON.stringify({ payload: { key_expr: 'octopai/fabric/ping' } }));
    expect(meshInner.summary).toBe('Published octopai/fabric/ping');
    const taskByArmId = parseSseEvent('task', JSON.stringify({ payload: { arm_id: 'arm-nori', status: 'failed' } }));
    expect(taskByArmId.summary).toBe('Task failed on arm');
    expect(taskByArmId.armId).toBe('arm-nori');
    const plain = parseSseEvent('task', 'not json');
    expect(plain.summary).toBe('task event received');
    expect(plain.payload).toBe('not json');
  });
});
