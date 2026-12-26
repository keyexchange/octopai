// OctopAI v2.0.0 — Studio regressions: blank prices, repeated submits, stale briefs, hidden errors
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { clearCsrfToken, setCsrfToken } from '../lib/api';
import type { TaskRecord } from '../lib/types';
import { RouterView } from '../views/RouterView';
import { SettingsView } from '../views/SettingsView';
import { installFetchStub, jsonResponse, makeTestArms, TEST_QUORUM, TEST_STATUS, TEST_TASK, TEST_USER } from './helpers';

type Handler = (url: string, init?: RequestInit) => Response | Promise<Response> | undefined;

function errorResponse(status: number, message: string): Response {
  return jsonResponse({ error: { code: 'internal_error', message } }, status);
}

function briefOf(armId: string, purpose: string) {
  return {
    arm_id: armId,
    current: { id: `br-${armId}`, arm_id: armId, version: 1, purpose, refuse: '', good_result: '' },
    history: [],
    model: { default_provider_id: null, default_model: `model-${armId}` },
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

describe('Settings: Quality & Costs', () => {
  const arms = makeTestArms();

  beforeEach(() => {
    clearCsrfToken();
    setCsrfToken('c'.repeat(64));
  });

  async function openQuality(handler: Handler) {
    installFetchStub((url, init) => {
      const custom = handler(url, init);
      if (custom) return custom;
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      if (url === '/api/v1/model-prices') return jsonResponse({ prices: [], unit: '', note: '' });
      if (url.startsWith('/api/v1/model-calls')) return jsonResponse({ model_calls: [] });
      if (url === '/api/v1/reviews/stats') return jsonResponse({ reviewers: [] });
      if (url === '/api/v1/arms') return jsonResponse({ arms, quorum: TEST_QUORUM });
      if (url.endsWith('/brief')) return jsonResponse(briefOf(arms[0].id, 'First purpose'));
      return jsonResponse({});
    });
    render(<SettingsView user={TEST_USER} status={TEST_STATUS} onRefreshAll={vi.fn()} notify={vi.fn()} />);
    await userEvent.click(screen.getByRole('tab', { name: 'Quality & Costs' }));
    await screen.findByLabelText('Model name');
  }

  it('refuses a blank price instead of saving it as free, but accepts an explicit 0', async () => {
    const saved: unknown[] = [];
    await openQuality((url, init) => {
      if (url === '/api/v1/model-prices' && init?.method === 'POST') {
        saved.push(JSON.parse(String(init.body)));
        return jsonResponse({ price: {} });
      }
      return undefined;
    });
    const input = screen.getByLabelText('Input USD / 1M tok');
    const output = screen.getByLabelText('Output USD / 1M tok');
    const save = screen.getByRole('button', { name: 'Save Model Price' });

    await userEvent.type(screen.getByLabelText('Model name'), 'some-model');
    await userEvent.click(save);
    expect(await screen.findByText(/Enter both prices/)).toBeTruthy();
    await userEvent.type(input, '3');
    await userEvent.type(output, '   ');
    await userEvent.click(save);
    expect(saved).toEqual([]);

    await userEvent.clear(input);
    await userEvent.type(input, '0');
    await userEvent.clear(output);
    await userEvent.type(output, '0');
    await userEvent.click(save);
    await waitFor(() =>
      expect(saved).toEqual([{ model: 'some-model', input_usd_per_mtok: 0, output_usd_per_mtok: 0 }]),
    );
  });

  it('ignores a late brief of another arm and does not allow saving while the brief loads', async () => {
    const slow = deferred<Response>();
    const fast = deferred<Response>();
    const saved: Array<{ url: string; body: { purpose: string } }> = [];
    await openQuality((url, init) => {
      if (url.endsWith('/brief') && init?.method === 'POST') {
        saved.push({ url, body: JSON.parse(String(init.body)) as { purpose: string } });
        return jsonResponse({ brief: {} });
      }
      if (url.includes(`/arms/${arms[0].id}/brief`)) return slow.promise;
      if (url.includes(`/arms/${arms[1].id}/brief`)) return fast.promise;
      return undefined;
    });
    const saveBrief = screen.getByRole<HTMLButtonElement>('button', { name: 'Save Arm Brief' });
    const saveModel = screen.getByRole<HTMLButtonElement>('button', { name: 'Save Default Model' });
    const purpose = screen.getByLabelText<HTMLTextAreaElement>('Purpose');

    await userEvent.selectOptions(screen.getByLabelText('Select arm for brief'), arms[1].id);
    expect(saveBrief.disabled).toBe(true);
    expect(saveModel.disabled).toBe(true);
    expect(purpose.disabled).toBe(true);

    await act(async () => fast.resolve(jsonResponse(briefOf(arms[1].id, 'Second purpose'))));
    await waitFor(() => expect(purpose.value).toBe('Second purpose'));
    await act(async () => slow.resolve(jsonResponse(briefOf(arms[0].id, 'First purpose'))));
    expect(purpose.value).toBe('Second purpose');

    await userEvent.click(saveBrief);
    await waitFor(() => expect(saved).toHaveLength(1));
    expect(saved[0].url).toContain(arms[1].id);
    expect(saved[0].body.purpose).toBe('Second purpose');
  });

  it('does not keep the previous brief when the next one fails to load, and offers a retry', async () => {
    let fail = true;
    await openQuality((url) => {
      if (url.includes(`/arms/${arms[1].id}/brief`)) {
        return fail ? errorResponse(500, 'brief down') : jsonResponse(briefOf(arms[1].id, 'Second purpose'));
      }
      return undefined;
    });
    const purpose = screen.getByLabelText<HTMLTextAreaElement>('Purpose');
    await waitFor(() => expect(purpose.value).toBe('First purpose'));

    await userEvent.selectOptions(screen.getByLabelText('Select arm for brief'), arms[1].id);
    expect(await screen.findByText('brief down')).toBeTruthy();
    expect(purpose.value).toBe('');
    expect(screen.queryByText('No brief saved for this arm yet.')).toBeNull();
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Save Arm Brief' }).disabled).toBe(true);

    fail = false;
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(purpose.value).toBe('Second purpose'));
  });

  it('shows failed loads instead of claiming there is no data', async () => {
    await openQuality((url) => {
      if (url === '/api/v1/model-prices') return errorResponse(500, 'prices down');
      if (url.startsWith('/api/v1/model-calls')) return errorResponse(500, 'calls down');
      if (url === '/api/v1/reviews/stats') return errorResponse(500, 'stats down');
      if (url === '/api/v1/arms') return errorResponse(500, 'arms down');
      return undefined;
    });
    for (const message of ['prices down', 'calls down', 'stats down', 'arms down']) {
      expect(await screen.findByText(message)).toBeTruthy();
    }
    expect(screen.queryByText('No model prices configured')).toBeNull();
    expect(screen.queryByText('No external model calls yet')).toBeNull();
    expect(screen.queryByText('No reviews recorded yet')).toBeNull();
  });
});

describe('Router: background tasks', () => {
  const running: TaskRecord = { ...TEST_TASK, id: 'task-bg', status: 'running' };

  beforeEach(() => {
    clearCsrfToken();
    setCsrfToken('d'.repeat(64));
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  function renderRouter(handler: Handler) {
    installFetchStub((url, init) => {
      const custom = handler(url, init);
      if (custom) return custom;
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [], total: 0 });
      if (url === '/api/v1/ledger/overview') return jsonResponse({ accounts: [], entries: [], mandates: [], escrows: [] });
      if (url === '/api/v1/providers') return jsonResponse({ providers: [] });
      return jsonResponse({});
    });
    const notify = vi.fn();
    const view = render(
      <RouterView userRole="operator" onPulseArm={vi.fn()} onMoodFlash={vi.fn()} onRefreshStatus={vi.fn()} notify={notify} />,
    );
    return { notify, ...view };
  }

  it('repeats a submit with the same Idempotency-Key until one is answered', async () => {
    const keys: Array<string | null> = [];
    let lost = true;
    renderRouter((url, init) => {
      if (url === '/api/v1/tasks' && init?.method === 'POST') {
        keys.push(new Headers(init.headers).get('Idempotency-Key'));
        if (lost) return Promise.reject(new TypeError('reply lost'));
        return jsonResponse({ task: { ...running, status: 'completed' } }, 202);
      }
      return undefined;
    });
    const submit = async () => {
      const count = keys.length;
      await userEvent.click(await screen.findByRole('button', { name: 'Submit Background Task' }));
      await waitFor(() => expect(keys).toHaveLength(count + 1));
    };
    await userEvent.type(screen.getByLabelText('Prompt'), 'Run once');
    await userEvent.click(screen.getByLabelText('Run in background'));

    await submit();
    expect(keys[0]).toMatch(/^[0-9a-f]{32}$/);
    await submit();
    expect(keys[1]).toBe(keys[0]);

    // A changed request is a new task.
    await userEvent.type(screen.getByLabelText('Prompt'), ' more');
    await submit();
    expect(keys[2]).not.toBe(keys[0]);

    // Once a task was accepted, the same request again is meant as a second task.
    lost = false;
    await submit();
    expect(keys[3]).toBe(keys[2]);
    await submit();
    expect(keys[4]).not.toBe(keys[3]);
  });

  it('updates a running task by itself and stops asking when none is running', async () => {
    vi.useFakeTimers();
    let status: TaskRecord['status'] = 'running';
    let lists = 0;
    renderRouter((url) => {
      if (url.startsWith('/api/v1/tasks?')) {
        lists += 1;
        return jsonResponse({ tasks: [{ ...running, status }], total: 1 });
      }
      if (url === '/api/v1/tasks/task-bg') return jsonResponse({ task: { ...running, status }, candidates: [] });
      return undefined;
    });
    const flush = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
    await flush(0);
    fireEvent.click(screen.getByText(running.prompt));
    await flush(0);
    expect(screen.getByRole('button', { name: 'Cancel Task' })).toBeTruthy();

    status = 'completed';
    await flush(3_100);
    expect(screen.queryByRole('button', { name: 'Cancel Task' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull();

    const before = lists;
    await flush(30_000);
    expect(lists).toBe(before);
  });

  it('stops asking about running tasks when the view is closed', async () => {
    vi.useFakeTimers();
    let lists = 0;
    const { unmount } = renderRouter((url) => {
      if (!url.startsWith('/api/v1/tasks?')) return undefined;
      lists += 1;
      return jsonResponse({ tasks: [running], total: 1 });
    });
    // Let the first load render before the wait for the next lookup starts.
    for (const ms of [0, 3_100]) {
      await act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
    }
    expect(lists).toBeGreaterThan(1);
    unmount();
    const before = lists;
    await vi.advanceTimersByTimeAsync(30_000);
    expect(lists).toBe(before);
  });

  it.each([
    ['cancelled', 'Task cancelled'],
    ['completed', 'Task already finished'],
    ['running', 'Task is still stopping'],
  ] as const)('reports a cancel answered with %s as "%s"', async (status, title) => {
    const { notify } = renderRouter((url) => {
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [running], total: 1 });
      if (url === '/api/v1/tasks/task-bg/cancel') return jsonResponse({ task: { ...running, status } });
      return undefined;
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title })));
  });
});
