import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ArmInspectorDrawer } from '../components/ArmInspectorDrawer';
import { AuthScreen } from '../components/AuthScreen';
import { CommandPalette } from '../components/CommandPalette';
import { ErrorBoundary } from '../components/ErrorBoundary';
import { FabricMap } from '../components/FabricMap';
import { ConfirmModal, Drawer, Modal } from '../components/Modal';
import {
  CopyButton,
  EmptyState,
  ErrorBanner,
  JsonBlock,
  KpiCard,
  LoadingBlock,
  PasswordMeter,
  StatusPill,
} from '../components/Primitives';
import { ToastHost } from '../components/ToastHost';
import { clearCsrfToken } from '../lib/api';
import { installFetchStub, jsonResponse, makeTestArms, TEST_QUORUM, TEST_STATUS, TEST_USER } from './helpers';

describe('shared UI components', () => {
  beforeEach(() => clearCsrfToken());

  it('renders ToastHost with mounted aria-live region when empty, sticker, and dismisses', async () => {
    const onDismiss = vi.fn();
    const { rerender } = render(<ToastHost toasts={[]} onDismiss={onDismiss} />);
    const live = screen.getByLabelText('Notifications');
    expect(live.getAttribute('aria-live')).toBe('polite');
    expect(screen.queryByRole('status')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();

    rerender(
      <ToastHost
        toasts={[
          { id: '1', title: 'Routed', message: 'To Coral', tone: 'good', sticker: 'routed' },
          { id: '2', title: 'Failed', tone: 'bad' },
        ]}
        onDismiss={onDismiss}
      />,
    );
    expect(screen.getByText('Routed')).toBeTruthy();
    expect(screen.getByRole('alert')).toBeTruthy();
    await userEvent.click(screen.getAllByLabelText('Dismiss notification')[0]);
    expect(onDismiss).toHaveBeenCalledWith('1');
  });

  it('handles Modal, ConfirmModal, and Drawer close interactions', async () => {
    const onClose = vi.fn();
    const onConfirm = vi.fn();
    const { rerender } = render(
      <Modal open title="Details" subtitle="Sub" onClose={onClose}>
        <p>Body</p>
      </Modal>,
    );
    expect(screen.getByRole('dialog', { name: 'Details' })).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.mouseDown(screen.getByRole('presentation'));
    expect(onClose).toHaveBeenCalledTimes(2);
    await userEvent.click(screen.getByLabelText('Close dialog'));
    expect(onClose).toHaveBeenCalledTimes(3);

    rerender(
      <ConfirmModal
        open
        title="Delete?"
        description="Cannot undo"
        danger
        onConfirm={onConfirm}
        onCancel={onClose}
      />,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Confirm' }));
    expect(onConfirm).toHaveBeenCalledTimes(1);

    const onDrawerClose = vi.fn();
    rerender(
      <Drawer open title="Panel" subtitle="Info" onClose={onDrawerClose}>
        <span>Inside</span>
      </Drawer>,
    );
    fireEvent.keyDown(window, { key: 'Escape' });
    fireEvent.mouseDown(screen.getByRole('presentation'));
    await userEvent.click(screen.getByLabelText('Close panel'));
    expect(onDrawerClose).toHaveBeenCalledTimes(3);
  });

  it('renders Primitives including CopyButton and PasswordMeter', async () => {
    const onRetry = vi.fn();
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error('no')) },
    });

    render(
      <div>
        <KpiCard label="Arms" metricKey="arms" bindColor="pass_rate" tone="good" display="8 / 8" detail="OK" />
        <StatusPill tone="info">Live</StatusPill>
        <EmptyState title="Nothing" description="Empty" sticker="memory" action={<button type="button">Go</button>} />
        <EmptyState title="Cozy" description="Idle" compact />
        <ErrorBanner message="Network down" onRetry={onRetry} />
        <LoadingBlock />
        <CopyButton text="secret-value" />
        <PasswordMeter password="" />
        <PasswordMeter password="short" />
        <PasswordMeter password="abcdefghijkl" />
        <PasswordMeter password="Pelagic-Reef-Otti-2026!" />
        <JsonBlock data={{ a: 1 }} />
        <JsonBlock data="raw text" />
      </div>,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(onRetry).toHaveBeenCalledTimes(1);

    const copyBtn = screen.getByRole('button', { name: 'Copy' });
    await userEvent.click(copyBtn);
    expect(await screen.findByText('Copied')).toBeTruthy();
    await userEvent.click(copyBtn);
    expect(await screen.findByText('Unavailable')).toBeTruthy();
  });

  it('navigates and executes actions in CommandPalette', async () => {
    const onClose = vi.fn();
    const onSelectView = vi.fn();
    const onToggleTheme = vi.fn();
    const onRefresh = vi.fn();
    const assignSpy = vi.fn();
    Object.defineProperty(window, 'location', {
      configurable: true,
      value: { ...window.location, assign: assignSpy },
    });

    render(
      <CommandPalette
        open
        theme="dark"
        onClose={onClose}
        onSelectView={onSelectView}
        onToggleTheme={onToggleTheme}
        onRefresh={onRefresh}
      />,
    );
    const input = screen.getByLabelText('Search commands');
    fireEvent.keyDown(input, { key: 'ArrowDown' });
    fireEvent.keyDown(input, { key: 'ArrowUp' });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(onSelectView).toHaveBeenCalledWith('fabric');

    await userEvent.type(input, 'Alabaster');
    await userEvent.click(screen.getByText(/Switch to Alabaster Reef/));
    expect(onToggleTheme).toHaveBeenCalled();

    await userEvent.clear(input);
    await userEvent.type(input, 'Refresh live');
    await userEvent.click(screen.getByText('Refresh live node status'));
    expect(onRefresh).toHaveBeenCalled();

    await userEvent.clear(input);
    await userEvent.type(input, 'documentation');
    await userEvent.click(screen.getByText('Open interactive documentation'));
    expect(assignSpy).toHaveBeenCalledWith('/docs/');

    await userEvent.clear(input);
    await userEvent.type(input, 'zzzz-nonexistent');
    expect(screen.getByText('No matching workspaces or actions.')).toBeTruthy();

    fireEvent.keyDown(input, { key: 'Escape' });
    fireEvent.mouseDown(screen.getByRole('presentation'));
    expect(onClose).toHaveBeenCalled();
  });

  it('renders FabricMap empty and populated states with keyboard/click selection', async () => {
    const onSelect = vi.fn();
    const { rerender } = render(
      <FabricMap
        arms={[]}
        quorum={null}
        mood="calm"
        activeArmIds={new Set()}
        selectedArmId={null}
        onSelectArm={onSelect}
      />,
    );
    expect(screen.getByText('No arms reported yet')).toBeTruthy();

    const arms = makeTestArms();
    arms[1].status = 'busy';
    arms[2].status = 'degraded';
    arms[3].status = 'quarantined';
    arms[4].fault_mode = 'equivocate';

    rerender(
      <FabricMap
        arms={arms}
        quorum={TEST_QUORUM}
        mood="alert"
        activeArmIds={new Set(['arm-coral'])}
        selectedArmId="arm-nori"
        onSelectArm={onSelect}
      />,
    );
    const coralNode = screen.getByRole('button', { name: /Inspect Coral/ });
    fireEvent.click(coralNode);
    fireEvent.keyDown(coralNode, { key: 'Enter' });
    expect(onSelect).toHaveBeenCalledTimes(2);
    expect(screen.getByText('Quarantined')).toBeTruthy();
  });

  it('updates fault mode and rehabilitates arm in ArmInspectorDrawer', async () => {
    const notify = vi.fn();
    const onUpdated = vi.fn();
    const onRoute = vi.fn();
    const onClose = vi.fn();
    let fail = false;
    installFetchStub(() =>
      fail
        ? jsonResponse({ error: { code: 'forbidden', message: 'Denied' } }, 403)
        : jsonResponse({ ok: true }),
    );

    const arm = { ...makeTestArms()[3], status: 'quarantined' as const, fault_mode: 'equivocate' as const, last_active_at: '2026-12-16T03:00:00Z' };
    const { rerender } = render(
      <ArmInspectorDrawer
        arm={arm}
        userRole="admin"
        onClose={onClose}
        onUpdated={onUpdated}
        onRouteWithCapability={onRoute}
        notify={notify}
      />,
    );
    await userEvent.selectOptions(screen.getByLabelText('Fault mode'), 'silent');
    await userEvent.click(screen.getByRole('button', { name: 'Apply fault mode' }));
    await waitFor(() => expect(onUpdated).toHaveBeenCalledTimes(1));

    await userEvent.click(screen.getByRole('button', { name: 'Rehabilitate' }));
    await waitFor(() => expect(onUpdated).toHaveBeenCalledTimes(2));

    fail = true;
    await userEvent.click(screen.getByRole('button', { name: 'Rehabilitate' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ tone: 'bad' })));

    await userEvent.click(screen.getByRole('button', { name: 'verify' }));
    expect(onRoute).toHaveBeenCalledWith('verify');

    rerender(
      <ArmInspectorDrawer
        arm={arm}
        userRole="viewer"
        onClose={onClose}
        onUpdated={onUpdated}
        notify={notify}
      />,
    );
    expect(screen.getByText('Requires operator or admin role.')).toBeTruthy();
  });

  it('handles AuthScreen setup, login, register, validation, and status error', async () => {
    const onAuth = vi.fn();
    const onToggle = vi.fn();
    const onRetry = vi.fn();
    installFetchStub((url) => {
      if (url === '/api/v1/auth/setup') return jsonResponse({ user: TEST_USER, csrf_token: 'c1' });
      if (url === '/api/v1/auth/login') return jsonResponse({ error: { code: 'unauthorized', message: 'Bad credentials' } }, 401);
      if (url === '/api/v1/auth/register') return jsonResponse({ user: { ...TEST_USER, username: 'bob' }, csrf_token: 'c2' });
      return jsonResponse({});
    });

    const { rerender } = render(
      <AuthScreen
        status={{ ...TEST_STATUS, setup_required: true }}
        statusError={null}
        setupRequired
        theme="dark"
        onToggleTheme={onToggle}
        onRetryStatus={onRetry}
        onAuthenticated={onAuth}
      />,
    );
    expect(screen.getByText('8/8 arms healthy')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Create Admin Account' }));
    expect(screen.getByText('Please enter a username.')).toBeTruthy();

    await userEvent.type(screen.getByLabelText('Username'), 'ash');
    await userEvent.type(screen.getByLabelText('Display name'), 'Ash Mozano');
    await userEvent.type(screen.getByLabelText('Password'), 'Pelagic-Reef-Otti-2026!');
    await userEvent.click(screen.getByRole('button', { name: 'Create Admin Account' }));
    await waitFor(() => expect(onAuth).toHaveBeenCalledWith(TEST_USER));

    // Switch to login & register with light theme and status error
    rerender(
      <AuthScreen
        status={null}
        statusError="Offline"
        setupRequired={false}
        theme="light"
        onToggleTheme={onToggle}
        onRetryStatus={onRetry}
        onAuthenticated={onAuth}
      />,
    );
    expect(screen.getByText('Offline')).toBeTruthy();
    await userEvent.type(screen.getByLabelText('Password'), 'wrong');
    await userEvent.click(screen.getByRole('button', { name: 'Sign In' }));
    expect(await screen.findByText('Bad credentials')).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'Create Workspace' }));
    await userEvent.clear(screen.getByLabelText('Password'));
    await userEvent.type(screen.getByLabelText('Password'), 'Another-Strong-Pass-2026!');
    await userEvent.click(screen.getByRole('button', { name: 'Create Workspace' }));
    await waitFor(() => expect(onAuth).toHaveBeenCalledTimes(2));

    await userEvent.click(screen.getByLabelText('Switch to dark theme'));
    expect(onToggle).toHaveBeenCalled();

    // Hides Create Workspace tab when allow_public_registration is false
    rerender(
      <AuthScreen
        status={{ ...TEST_STATUS, allow_public_registration: false }}
        statusError={null}
        setupRequired={false}
        theme="dark"
        onToggleTheme={onToggle}
        onRetryStatus={onRetry}
        onAuthenticated={onAuth}
      />,
    );
    expect(screen.queryByRole('tab', { name: 'Create Workspace' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Sign In' })).toBeTruthy();
  });

  it('catches rendering crashes inside ErrorBoundary and offers reload recovery', () => {
    const errSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
    function Boom(): never {
      throw new Error('Synthetic render boom');
    }
    try {
      render(
        <ErrorBoundary>
          <Boom />
        </ErrorBoundary>,
      );
      expect(screen.getByRole('alert')).toBeTruthy();
      expect(screen.getByText('Something went wrong')).toBeTruthy();
      expect(screen.getByText('Synthetic render boom')).toBeTruthy();
      expect(screen.getByRole('button', { name: 'Reload Studio' })).toBeTruthy();
    } finally {
      errSpy.mockRestore();
    }
  });
});
