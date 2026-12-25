import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { clearCsrfToken } from '../lib/api';
import { CodecsView } from '../views/CodecsView';
import { ConsensusView } from '../views/ConsensusView';
import { FabricView } from '../views/FabricView';
import { RouterView } from '../views/RouterView';
import {
  installFetchStub,
  jsonResponse,
  makeTestArms,
  TEST_QUORUM,
  TEST_STATUS,
  TEST_TASK,
} from './helpers';

describe('core Studio views', () => {
  beforeEach(() => clearCsrfToken());

  it('renders FabricView honest empty state, dispatches quick task, and shows populated chart & warnings', async () => {
    const notify = vi.fn();
    const onPulse = vi.fn();
    const onMood = vi.fn();
    const onNav = vi.fn();
    const onRefresh = vi.fn();
    let tasks = [] as typeof TEST_TASK[];
    installFetchStub((url, init) => {
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks, total: tasks.length });
      if (url === '/api/v1/tasks/route' && init?.method === 'POST') {
        tasks = [{ ...TEST_TASK, latency_ms: 310, stage_timings_ms: { route_ms: 10, memory_ms: 20, execute_ms: 200, bft_ms: 60, settle_ms: 20 } }];
        return jsonResponse({ task: tasks[0], candidates: [], bft_round: null, compression: null, settlement: null }, 201);
      }
      return jsonResponse({});
    });

    const { rerender } = render(
      <FabricView
        status={TEST_STATUS}
        arms={makeTestArms()}
        quorum={TEST_QUORUM}
        armsError={null}
        mood="cozy"
        activeArmIds={new Set()}
        selectedArmId={null}
        events={[]}
        sseState="connecting"
        userRole="admin"
        onSelectArm={vi.fn()}
        onPulseArm={onPulse}
        onRefreshAll={onRefresh}
        onNavigate={onNav}
        onMoodFlash={onMood}
        notify={notify}
      />,
    );
    await waitFor(() => expect(screen.getAllByText('No runs yet').length).toBeGreaterThanOrEqual(2));
    expect(screen.getByText('No live events yet')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Run First Task' }));
    await waitFor(() => expect(onPulse).toHaveBeenCalledWith('arm-coral'));
    expect(await screen.findByLabelText(/Stacked bar chart/)).toBeTruthy();
    expect(screen.getByText('300 ms budget')).toBeTruthy();

    rerender(
      <FabricView
        status={{
          ...TEST_STATUS,
          arms_healthy: 6,
          arms_quarantined: 2,
          ledger_balanced: false,
          bft_height: 4,
          tasks_total: 1,
          latency_ms: { p50: 14.2, p95: 310, p99: 310, last: 310, budget_ms: 300, samples: 1 },
        }}
        arms={makeTestArms()}
        quorum={{ ...TEST_QUORUM, healthy: 6, quarantined: 2 }}
        armsError="Temporary glitch"
        mood="alert"
        activeArmIds={new Set(['arm-coral'])}
        selectedArmId={null}
        events={[
          { uid: 'e1', kind: 'task', summary: 'Task completed', receivedAt: '2026-12-16T03:00:00Z', payload: {} },
          { uid: 'e2', kind: 'bft', summary: 'Block #1', receivedAt: '2026-12-16T03:00:01Z', payload: {} },
          { uid: 'e3', kind: 'ledger', summary: 'Settled', receivedAt: '2026-12-16T03:00:02Z', payload: {} },
          { uid: 'e4', kind: 'mesh', summary: 'Published', receivedAt: '2026-12-16T03:00:03Z', payload: {} },
        ]}
        sseState="live"
        userRole="admin"
        onSelectArm={vi.fn()}
        onPulseArm={onPulse}
        onRefreshAll={onRefresh}
        onNavigate={onNav}
        onMoodFlash={onMood}
        notify={notify}
      />,
    );
    expect(screen.getByText(/2 arms are quarantined/)).toBeTruthy();
    expect(screen.getByText('Imbalanced')).toBeTruthy();
    expect(screen.getByText('14.2 ms p50')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Studio' }));
    expect(onNav).toHaveBeenCalledWith('router');
  });

  it('previews, validates, dispatches, and inspects tasks in RouterView', async () => {
    const notify = vi.fn();
    const candidates = [
      { arm_id: 'arm-coral', arm_name: 'Coral', total_score: 0.92, trust_component: 0.25, latency_component: 0.2, cost_component: 0.15, capability_component: 0.22, locality_component: 0.1, eligible: true, exclusion_reason: null },
      { arm_id: 'arm-kuro', arm_name: 'Kuro', total_score: 0, trust_component: 0, latency_component: 0, cost_component: 0, capability_component: 0, locality_component: 0, eligible: false, exclusion_reason: 'quarantined' },
    ];
    installFetchStub((url) => {
      if (url.startsWith('/api/v1/tasks?')) return jsonResponse({ tasks: [TEST_TASK], total: 1 });
      if (url === '/api/v1/tasks/task-1') return jsonResponse({ task: TEST_TASK, candidates, bft_round: null });
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({
          accounts: [],
          entries: [],
          mandates: [{ id: 'm1', label: 'Daily', account_id: 'acct:operator', max_total_ukex: 5_000_000, max_per_tx_ukex: 1_000_000, spent_ukex: 0, allowed_categories: ['task'], status: 'active', created_at: '2026-12-16T00:00:00Z' }],
          invariant: { balanced: true, total_debits_ukex: '0', total_credits_ukex: '0', entries_count: 0, head_hash: 'h', chain_valid: true },
          escrows: [],
        });
      }
      if (url === '/api/v1/providers') {
        return jsonResponse({ providers: [{ id: 'p1', name: 'Ollama', kind: 'openai_compat', base_url: 'http://127.0.0.1:11434/v1', has_api_key: false }] });
      }
      if (url === '/api/v1/tasks/preview-route') return jsonResponse({ inferred_capability: 'reason', candidates });
      if (url === '/api/v1/tasks/route') {
        return jsonResponse({
          task: TEST_TASK,
          candidates,
          bft_round: null,
          compression: { bytes_saved_pct: 41.5 },
          settlement: { id: 'le-1', amount_ukex: 1200, created_at: '2026-12-16T03:00:00Z' },
        }, 201);
      }
      return jsonResponse({});
    });

    render(
      <RouterView
        userRole="admin"
        initialCapability="reason"
        onPulseArm={vi.fn()}
        onMoodFlash={vi.fn()}
        onRefreshStatus={vi.fn()}
        notify={notify}
      />,
    );

    // Empty prompt validation
    await userEvent.click(screen.getByRole('button', { name: 'Route & Execute Task' }));
    expect(screen.getByText('Please enter a prompt to route.')).toBeTruthy();

    // Example prompt + strategy + preview
    await userEvent.click(screen.getByRole('button', { name: 'Memory paging' }));
    await userEvent.click(screen.getByRole('radio', { name: 'Lowest latency' }));
    await userEvent.click(screen.getByRole('button', { name: 'Preview route' }));
    expect(await screen.findByText('Top pick')).toBeTruthy();
    expect(screen.getByText('quarantined')).toBeTruthy();

    // Invalid budget & invalid JSON context
    const budget = screen.getByLabelText('Max budget (KEX)');
    await userEvent.clear(budget);
    await userEvent.type(budget, '-5');
    await userEvent.click(screen.getByRole('button', { name: 'Route & Execute Task' }));
    expect(screen.getByText(/valid positive KEX budget/)).toBeTruthy();
    await userEvent.clear(budget);
    await userEvent.type(budget, '0.05');

    fireEvent.change(screen.getByLabelText('JSON context (optional)'), { target: { value: '{bad' } });
    await userEvent.click(screen.getByRole('button', { name: 'Route & Execute Task' }));
    expect(screen.getByText(/not valid JSON/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText('JSON context (optional)'), { target: { value: '{"ok":true}' } });

    // Dispatch & inspect result tabs
    await userEvent.click(screen.getByRole('button', { name: 'Route & Execute Task' }));
    expect(await screen.findByText(/Tiered paging bounds active context/)).toBeTruthy();
    expect(screen.getByText(/Local kernel/)).toBeTruthy();

    await userEvent.click(screen.getByRole('tab', { name: 'TOON' }));
    expect(screen.getByText(/arm: Coral/)).toBeTruthy();
    await userEvent.click(screen.getByRole('tab', { name: 'provenance' }));
    expect(screen.getByText('blake3:prov1234567890abcdef')).toBeTruthy();
    expect(screen.getByText('Settlement receipt')).toBeTruthy();

    // Filter history & click row
    await userEvent.type(screen.getByLabelText('Filter tasks'), 'nonexistent');
    expect(screen.getByText('No matching tasks')).toBeTruthy();
    await userEvent.clear(screen.getByLabelText('Filter tasks'));
    await userEvent.click(screen.getByText(TEST_TASK.prompt));
    await waitFor(() => expect(screen.getByText(/Tiered paging bounds active context/)).toBeTruthy());
  });

  it('runs BFT proposals, fault drills, chain verification, and drawers in ConsensusView', async () => {
    const notify = vi.fn();
    let callIdx = 0;
    installFetchStub((url) => {
      if (url === '/api/v1/bft/status') {
        return jsonResponse({
          height: 1,
          head_hash: 'blake3:head0000111122223333',
          protocol: 'OctopAI-BFT',
          validators: [],
          quorum: TEST_QUORUM,
          recent_blocks: [
            { height: 1, hash: 'blake3:blk111111111111', parent_hash: 'blake3:000000000000', topic: 'genesis-check', proposer_id: 'arm-coral', created_at: '2026-12-16T03:00:00Z' },
          ],
          slashing_evidence: [
            { id: 'sl-1', arm_id: 'arm-kuro', arm_name: 'Kuro', height: 1, offense: 'equivocate', slashed_ukex: 2_000_000, evidence_hash: 'blake3:ev1' },
          ],
        });
      }
      if (url === '/api/v1/bft/propose') {
        callIdx += 1;
        if (callIdx === 1) {
          return jsonResponse({
            committed: true,
            block: { height: 2, hash: 'h2', parent_hash: 'h1' },
            round: { proposer_id: 'arm-coral', prevotes_valid: 7, precommits_valid: 7 },
            new_slashes: [{ arm_id: 'arm-nori', slashed_ukex: 1_000_000 }],
          });
        }
        return jsonResponse({
          committed: false,
          block: null,
          round: { proposer_id: 'arm-coral', prevotes_valid: 5, precommits_valid: 5 },
          new_slashes: [],
        });
      }
      if (url === '/api/v1/bft/verify') {
        return jsonResponse({
          valid: true,
          blocks_checked: 2,
          signatures_verified: 14,
          head_hash: 'blake3:head',
          issues: [],
        });
      }
      return jsonResponse({});
    });

    render(
      <ConsensusView
        arms={makeTestArms()}
        userRole="admin"
        onSelectArm={vi.fn()}
        onRefreshAll={vi.fn()}
        onMoodFlash={vi.fn()}
        notify={notify}
      />,
    );
    expect(await screen.findByText('genesis-check')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: '1 rogue' }));
    expect(screen.getByText('7 honest vs 6 required')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Propose & Finalize Block' }));
    expect(await screen.findByText('Committed')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: '3 rogue' }));
    expect(screen.getByText('5 honest vs 6 required')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Propose & Finalize Block' }));
    expect(await screen.findByText('Refused — fail closed')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Clear' }));
    await userEvent.click(screen.getByRole('button', { name: 'Verify Full Chain' }));
    expect(await screen.findByText('Chain proof passed')).toBeTruthy();

    await userEvent.click(screen.getByText('genesis-check'));
    expect(screen.getByRole('dialog', { name: 'Block #1' })).toBeTruthy();
    await userEvent.click(screen.getByLabelText('Close panel'));

    await userEvent.click(screen.getByRole('button', { name: /Slashing evidence \(1\)/ }));
    expect(screen.getByText(/Proof: blake3:ev1/)).toBeTruthy();
  });

  it('encodes/decodes TOON and runs Graphlink context & vector deltas in CodecsView', async () => {
    const notify = vi.fn();
    let history = [] as Array<Record<string, unknown>>;
    const vecStats = {
      packet_b64: 'AAA=',
      raw_bytes: 256,
      compressed_bytes: 48,
      saved_pct: 81.25,
      compression_ratio: 5.33,
      dimensions: 64,
      kept_dims: 8,
      pruned_dims: 56,
      sparsity_pct: 87.5,
      cosine_similarity: 0.99912,
      rmse: 0.0021,
      max_abs_error: 0.009,
      blake3: 'blake3:1234567890abcdef',
      mode: 'i8',
      encode_us: 18,
      decode_us: 11,
    };
    installFetchStub((url) => {
      if (url === '/api/v1/codec/history') return jsonResponse({ history });
      if (url === '/api/v1/codec/toon/encode') {
        history = [{ id: 'h1', codec: 'toon', saved_pct: 48.2 }, { id: 'h2', codec: 'graphlink', saved_pct: -4 }];
        return jsonResponse({
          toon: 'fabric: keyexchange-local',
          json_bytes: 400,
          toon_bytes: 207,
          bytes_saved_pct: 48.2,
          json_est_tokens: 100,
          toon_est_tokens: 52,
          tokens_saved_pct: 48.0,
          roundtrip_lossless: true,
          elapsed_us: 42,
        });
      }
      if (url === '/api/v1/codec/toon/decode') return jsonResponse({ data: { fabric: 'keyexchange-local' }, elapsed_us: 19 });
      if (url === '/api/v1/codec/graphlink/context-delta') {
        return jsonResponse({
          vector_stats: vecStats,
          text_raw_bytes: 300,
          text_delta_bytes: 80,
          text_saved_pct: 73.3,
          added_segments: ['New rule: attach ML-DSA-65'],
          removed_count: 0,
          unchanged_count: 4,
          semantic_drift: 0.0412,
        });
      }
      if (url === '/api/v1/codec/graphlink/compress') return jsonResponse(vecStats);
      return jsonResponse({});
    });

    render(<CodecsView userRole="operator" notify={notify} />);
    expect(await screen.findByText('No compression runs yet')).toBeTruthy();

    // Empty decode error
    await userEvent.click(screen.getByRole('button', { name: /Decode TOON/ }));
    expect(screen.getByText(/Enter TOON text/)).toBeTruthy();

    // Encode & decode
    await userEvent.click(screen.getByRole('button', { name: /Encode JSON/ }));
    expect(await screen.findByText('Lossless')).toBeTruthy();
    expect(screen.getByLabelText(/Recent compression savings/)).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: /Decode TOON/ }));
    expect(await screen.findByText(/Decode 19 µs/)).toBeTruthy();

    // Invalid JSON
    fireEvent.change(screen.getByLabelText(/JSON \(example input/), { target: { value: '{oops' } });
    await userEvent.click(screen.getByRole('button', { name: /Encode JSON/ }));
    expect(screen.getByText('Input is not valid JSON.')).toBeTruthy();

    // Graphlink context delta
    await userEvent.click(screen.getByRole('tab', { name: 'Graphlink v2' }));
    await userEvent.click(screen.getByRole('button', { name: 'Compute Context Delta' }));
    expect(await screen.findByText('+ New rule: attach ML-DSA-65')).toBeTruthy();

    // Graphlink vector delta + mismatch check
    await userEvent.click(screen.getByRole('tab', { name: 'Vector Delta' }));
    await userEvent.click(screen.getByRole('button', { name: '16-d sparse drift' }));
    await userEvent.click(screen.getByRole('button', { name: 'bit1' }));
    await userEvent.click(screen.getByRole('button', { name: 'Compress Vector Delta' }));
    expect(await screen.findByText(/Kept 8 \/ 64 dims/)).toBeTruthy();

    fireEvent.change(screen.getByLabelText('Current vector'), { target: { value: '1, 2' } });
    await userEvent.click(screen.getByRole('button', { name: 'Compress Vector Delta' }));
    expect(screen.getByText(/Vector lengths must match/)).toBeTruthy();
  });
});
