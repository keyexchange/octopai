// OctopAI v1.1.1 — Fabric Overview & Live 8-Arm Map View
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useState, type FormEvent } from 'react';
import {
  Activity,
  ArrowRight,
  Clock,
  Scale,
  Send,
  ShieldCheck,
  Sparkles,
} from 'lucide-react';
import { FabricMap } from '../components/FabricMap';
import { EmptyState, ErrorBanner, KpiCard, LoadingBlock, StatusPill } from '../components/Primitives';
import type { NotifyFn } from '../components/ToastHost';
import { api, errorMessage } from '../lib/api';
import {
  formatKexCompact,
  formatMs,
  formatTime,
  hasRole,
  latencyTone,
  passRateTone,
  pluralize,
  shortHash,
  VOICE_BUDGET_MS,
} from '../lib/format';
import type {
  ArmSummary,
  LiveStreamItem,
  NodeStatus,
  OttiMood,
  QuorumInfo,
  TaskRecord,
  UserRole,
  ViewId,
} from '../lib/types';

interface FabricViewProps {
  status: NodeStatus | null;
  arms: ArmSummary[];
  quorum: QuorumInfo | null;
  armsError: string | null;
  mood: OttiMood;
  activeArmIds: ReadonlySet<string>;
  selectedArmId: string | null;
  events: LiveStreamItem[];
  sseState: 'live' | 'reconnecting' | 'connecting';
  userRole: UserRole;
  onSelectArm: (arm: ArmSummary) => void;
  onPulseArm: (armId: string) => void;
  onRefreshAll: () => Promise<void> | void;
  onNavigate: (view: ViewId) => void;
  onMoodFlash: (mood: OttiMood) => void;
  notify: NotifyFn;
}

const STAGE_COLORS = [
  { key: 'route_ms', label: 'Route', color: '#06B6D4' },
  { key: 'memory_ms', label: 'Memory', color: '#10B981' },
  { key: 'execute_ms', label: 'Execute', color: '#F06449' },
  { key: 'review_ms', label: 'Review', color: '#A855F7' },
  { key: 'bft_ms', label: 'BFT', color: '#6366F1' },
  { key: 'settle_ms', label: 'Settle', color: '#F59E0B' },
] as const;

export function FabricView({
  status,
  arms,
  quorum,
  armsError,
  mood,
  activeArmIds,
  selectedArmId,
  events,
  sseState,
  userRole,
  onSelectArm,
  onPulseArm,
  onRefreshAll,
  onNavigate,
  onMoodFlash,
  notify,
}: FabricViewProps) {
  const [tasks, setTasks] = useState<TaskRecord[]>([]);
  const [loadingTasks, setLoadingTasks] = useState(true);
  const [tasksError, setTasksError] = useState<string | null>(null);
  const [quickPrompt, setQuickPrompt] = useState('');
  const [dispatching, setDispatching] = useState(false);

  const loadTasks = useCallback(async () => {
    try {
      const res = await api.listTasks(16);
      setTasks(res.tasks ?? []);
      setTasksError(null);
    } catch (err) {
      setTasksError(errorMessage(err));
    } finally {
      setLoadingTasks(false);
    }
  }, []);

  useEffect(() => {
    void loadTasks();
  }, [loadTasks, status?.tasks_total]);

  const canRoute = hasRole(userRole, 'agent');

  const runQuickTask = async (e: FormEvent) => {
    e.preventDefault();
    const promptText =
      quickPrompt.trim() ||
      'Compare tiered memory paging against monolithic context windows.';
    setDispatching(true);
    onMoodFlash('thinking');
    try {
      const res = await api.routeTask({
        prompt: promptText,
        strategy: 'balanced',
        require_bft: true,
        compress_payload: true,
        max_budget_ukex: 50_000,
        mandate_id: null,
        preferred_provider_id: null,
        context_json: null,
      });
      onPulseArm(res.task.selected_arm_id);
      onMoodFlash(res.task.status === 'completed' ? 'joy' : 'alert');
      setQuickPrompt('');
      notify({
        title: `Routed to ${res.task.selected_arm_name ?? 'Unknown'}`,
        message: `${formatMs(res.task.latency_ms)} · ${formatKexCompact(res.task.cost_ukex)} · ${res.task.execution_engine ?? 'unknown'}`,
        tone: res.task.status === 'completed' ? 'good' : 'warn',
        sticker: 'routed',
      });
      await Promise.all([loadTasks(), Promise.resolve(onRefreshAll())]);
    } catch (err) {
      onMoodFlash('alert');
      notify({
        title: 'Task dispatch failed',
        message: errorMessage(err),
        tone: 'bad',
      });
    } finally {
      setDispatching(false);
    }
  };

  const healthyRatio =
    status && status.arms_total > 0 ? status.arms_healthy / status.arms_total : null;
  const budgetMs = status?.latency_ms.budget_ms ?? VOICE_BUDGET_MS;
  const hasLatency = Boolean(status && status.latency_ms.samples > 0);
  const chartTasks = [...tasks].reverse().slice(-12);
  const maxLatency = Math.max(
    1,
    ...chartTasks.map((t) => {
      const s = t.stage_timings_ms;
      const sum = STAGE_COLORS.reduce((acc, stage) => acc + Math.max(0, s?.[stage.key] ?? 0), 0);
      return Math.max(t.latency_ms ?? 0, sum);
    }),
  );
  const chartCeil = maxLatency > budgetMs * 0.65 ? Math.max(maxLatency * 1.15, budgetMs * 1.1) : maxLatency * 1.2;

  return (
    <div className="space-y-5 octo-view-enter">
      {armsError ? (
        <ErrorBanner
          title="Could not load arm topology"
          message={armsError}
          onRetry={() => void onRefreshAll()}
        />
      ) : null}

      {/* Adverse-state notice when quorum is impaired or ledger is unbalanced */}
      {status && (status.arms_quarantined > 0 || !status.ledger_balanced) ? (
        <ErrorBanner
          title="Fabric health warning"
          message={[
            status.arms_quarantined > 0
              ? `${status.arms_quarantined} arm${status.arms_quarantined === 1 ? ' is' : 's are'} quarantined (click an arm to inspect or rehabilitate).`
              : '',
            !status.ledger_balanced ? 'Ledger double-entry check reported an imbalance.' : '',
          ]
            .filter(Boolean)
            .join(' ')}
        />
      ) : null}

      {/* 4 Live KPI cards */}
      <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 xl:grid-cols-4">
        <KpiCard
          label="Healthy arms & quorum"
          metricKey="arms-healthy"
          bindColor="pass_rate"
          tone={
            quorum && !quorum.can_finalize
              ? 'bad'
              : passRateTone(healthyRatio)
          }
          display={status ? `${status.arms_healthy} / ${status.arms_total}` : '—'}
          detail={
            status
              ? `Quorum needs ${status.bft_quorum_size} · tolerates f=${status.bft_fault_tolerance_f}${
                  status.arms_quarantined > 0 ? ` · ${status.arms_quarantined} quarantined` : ''
                }`
              : 'Waiting for node status'
          }
          icon={<Activity className="h-4 w-4" />}
        />
        <KpiCard
          label="BFT chain height"
          metricKey="bft-height"
          tone="neutral"
          display={status ? `#${status.bft_height}` : '—'}
          detail={
            status
              ? status.bft_height === 0
                ? 'Genesis ready · no blocks finalized yet'
                : `${status.pq_algorithm}`
              : 'Waiting for node status'
          }
          icon={<ShieldCheck className="h-4 w-4" />}
        />
        <KpiCard
          label="Routed tasks & latency"
          metricKey="tasks-latency-p50"
          bindColor="lower_is_better"
          tone={hasLatency ? latencyTone(status?.latency_ms.p95, budgetMs) : 'neutral'}
          display={
            !status
              ? '—'
              : hasLatency
                ? `${formatMs(status.latency_ms.p50)} p50`
                : 'No runs yet'
          }
          detail={
            !status
              ? 'Waiting for node status'
              : hasLatency
                ? `${pluralize(status.tasks_total, 'task')} · p95 ${formatMs(status.latency_ms.p95)} vs ${budgetMs} ms budget`
                : `${pluralize(status.tasks_total, 'task')} · ${budgetMs} ms target budget`
          }
          icon={<Clock className="h-4 w-4" />}
        />
        <KpiCard
          label="Ledger integrity"
          metricKey="ledger-integrity"
          bindColor="pass_rate"
          tone={!status ? 'neutral' : status.ledger_balanced ? 'good' : 'bad'}
          display={!status ? '—' : status.ledger_balanced ? 'Balanced' : 'Imbalanced'}
          detail={
            status
              ? `${pluralize(status.ledger_entries, 'entry', 'entries')} · head ${shortHash(status.ledger_head_hash, 8, 4)}`
              : 'Waiting for node status'
          }
          icon={<Scale className="h-4 w-4" />}
        />
      </div>

      {/* Quick 1-click task bar */}
      <form
        onSubmit={runQuickTask}
        className="octo-card flex flex-col gap-2.5 p-3.5"
      >
        <div className="flex flex-col gap-2.5 sm:flex-row sm:items-center">
          <div className="flex items-center gap-2 text-xs font-semibold text-coral shrink-0 px-1">
            <Sparkles className="h-4 w-4" />
            <span>{status && status.tasks_total === 0 ? 'Run first task' : 'Quick route'}</span>
          </div>
          <input
            type="text"
            value={quickPrompt}
            onChange={(e) => setQuickPrompt(e.target.value)}
            placeholder={
              status && status.tasks_total === 0
                ? 'Ask Otti to route a task (or click Run First Task for a memory-paging comparison)…'
                : 'Ask Otti to route a task (or click Dispatch for a memory-paging comparison)…'
            }
            aria-label="Quick task prompt"
            className="octo-input flex-1"
            disabled={!canRoute || dispatching}
          />
          <div className="flex items-center gap-2 shrink-0">
            <button
              type="submit"
              className="octo-btn octo-btn-primary"
              disabled={!canRoute || dispatching}
            >
              <Send className="h-3.5 w-3.5" />
              {dispatching
                ? 'Routing…'
                : status && status.tasks_total === 0
                  ? 'Run First Task'
                  : 'Dispatch'}
            </button>
            <button
              type="button"
              className="octo-btn"
              onClick={() => onNavigate('router')}
            >
              Studio
              <ArrowRight className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
        {!canRoute ? (
          <p className="text-[11px] text-muted px-1">
            Dispatching tasks requires the agent, operator, or admin role.
          </p>
        ) : null}
      </form>

      {/* Main grid: 8-Arm Fabric Map + Live SSE Stream */}
      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        <section className="octo-card p-4 sm:p-5 xl:col-span-8 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-base font-bold text-ink">Live cognitive fabric</h2>
              <p className="text-xs text-muted">
                Click any arm to inspect its DID, wallet, trust arc, or trigger a fault drill.
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {status ? (
                <StatusPill tone="neutral" className="font-mono">
                  {status.memory_total} mem · {status.wasm_runs_total} wasm · {pluralize(status.products_total, 'item')}
                </StatusPill>
              ) : null}
            </div>
          </div>
          <FabricMap
            arms={arms}
            quorum={quorum}
            mood={mood}
            activeArmIds={activeArmIds}
            selectedArmId={selectedArmId}
            onSelectArm={onSelectArm}
          />
        </section>

        <section className="octo-card p-4 sm:p-5 xl:col-span-4 flex flex-col">
          <div className="flex items-center justify-between gap-2 mb-3">
            <div>
              <h2 className="text-base font-bold text-ink">Nervous system stream</h2>
              <p className="text-xs text-muted">Live server-sent events from this node</p>
            </div>
            <StatusPill
              tone={sseState === 'live' ? 'good' : sseState === 'connecting' ? 'info' : 'warn'}
            >
              <span
                className={`h-1.5 w-1.5 rounded-full bg-current ${
                  sseState === 'live' ? 'octo-live-dot' : ''
                }`}
              />
              {sseState === 'live'
                ? 'Live'
                : sseState === 'connecting'
                  ? 'Connecting'
                  : 'Reconnecting'}
            </StatusPill>
          </div>

          {events.length === 0 ? (
            <div className="flex-1 flex items-center">
              <div className="w-full">
                <EmptyState
                  compact
                  mood="cozy"
                  title="No live events yet"
                  description="Dispatch a task, propose a BFT block, or publish on the mesh to watch pulses arrive in real time."
                />
              </div>
            </div>
          ) : (
            <ul className="space-y-2 overflow-y-auto max-h-[430px] pr-1">
              {events.slice(0, 25).map((ev) => (
                <li
                  key={ev.uid}
                  className="octo-inset px-3 py-2.5 text-xs flex items-start justify-between gap-2"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5">
                      <StatusPill
                        tone={
                          ev.kind === 'task'
                            ? 'coral'
                            : ev.kind === 'bft'
                              ? 'indigo'
                              : ev.kind === 'ledger'
                                ? 'warn'
                                : ev.kind === 'mesh'
                                  ? 'info'
                                  : 'neutral'
                        }
                      >
                        {ev.kind}
                      </StatusPill>
                      <span className="font-mono text-[11px] text-muted">
                        {formatTime(ev.receivedAt)}
                      </span>
                    </div>
                    <p className="mt-1 text-secondary break-words leading-snug">{ev.summary}</p>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>

      {/* Latency & Stage Breakdown SVG chart */}
      <section className="octo-card p-4 sm:p-5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-base font-bold text-ink">Latency and stage breakdown</h2>
            <p className="text-xs text-muted">
              Measured execution stages across your most recent routed tasks
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-3 text-xs text-muted">
            {STAGE_COLORS.map((s) => (
              <span key={s.key} className="inline-flex items-center gap-1.5">
                <span
                  className="h-2.5 w-2.5 rounded-xs"
                  style={{ backgroundColor: s.color }}
                />
                {s.label}
              </span>
            ))}
          </div>
        </div>

        {loadingTasks && tasks.length === 0 ? (
          <LoadingBlock label="Loading recent task timings…" />
        ) : tasksError ? (
          <ErrorBanner message={tasksError} onRetry={() => void loadTasks()} />
        ) : chartTasks.length === 0 ? (
          <EmptyState
            compact
            sticker="routed"
            title="No runs yet"
            description="Run your first task above to plot real route, memory, execute, BFT, and settlement timings."
            action={
              <button
                type="button"
                className="octo-btn octo-btn-teal octo-btn-sm"
                onClick={() => onNavigate('router')}
              >
                Open Router Studio
              </button>
            }
          />
        ) : (
          <div className="octo-inset p-3 overflow-x-auto">
            <svg
              viewBox="0 0 720 190"
              className="w-full min-w-[460px] h-44 block"
              role="img"
              aria-label="Stacked bar chart of recent task stage latencies in milliseconds"
            >
              {[0, 0.5, 1].map((frac) => {
                const y = 152 - frac * 126;
                const labelVal = chartCeil * frac;
                return (
                  <g key={frac}>
                    <line
                      x1={52}
                      y1={y}
                      x2={704}
                      y2={y}
                      stroke="var(--border)"
                      strokeDasharray={frac === 0 ? undefined : '3 4'}
                    />
                    <text
                      x={46}
                      y={y + 4}
                      textAnchor="end"
                      fontSize="10"
                      fill="var(--ink-muted)"
                      className="font-mono"
                    >
                      {labelVal < 10 ? labelVal.toFixed(1) : Math.round(labelVal)}ms
                    </text>
                  </g>
                );
              })}
              {budgetMs <= chartCeil ? (
                <g>
                  <line
                    x1={52}
                    y1={152 - (budgetMs / chartCeil) * 126}
                    x2={704}
                    y2={152 - (budgetMs / chartCeil) * 126}
                    stroke="var(--rose)"
                    strokeWidth="1.3"
                    strokeDasharray="6 4"
                  />
                  <text
                    x={702}
                    y={146 - (budgetMs / chartCeil) * 126}
                    textAnchor="end"
                    fontSize="9.5"
                    fill="var(--rose)"
                  >
                    {budgetMs} ms budget
                  </text>
                </g>
              ) : null}
              {chartTasks.map((task, idx) => {
                const slot = 640 / chartTasks.length;
                const barW = Math.min(36, Math.max(12, slot * 0.62));
                const bx = 58 + idx * slot + (slot - barW) / 2;
                let cursorY = 152;
                return (
                  <g key={task.id}>
                    <title>
                      {`${task.selected_arm_name ?? 'Unknown'}: ${formatMs(task.latency_ms)} (${task.capability ?? ''}${task.prompt ? ` · ${task.prompt.slice(0, 60)}` : ''})`}
                    </title>
                    {STAGE_COLORS.map((stage) => {
                      const ms = Math.max(0, task.stage_timings_ms?.[stage.key] ?? 0);
                      const h = (ms / chartCeil) * 126;
                      cursorY -= h;
                      return (
                        <rect
                          key={stage.key}
                          x={bx}
                          y={cursorY}
                          width={barW}
                          height={Math.max(0, h)}
                          fill={stage.color}
                          rx={1.5}
                        />
                      );
                    })}
                    <text
                      x={bx + barW / 2}
                      y={170}
                      textAnchor="middle"
                      fontSize="9.5"
                      fill="var(--ink-muted)"
                    >
                      {(task.selected_arm_name ?? 'Unknown').slice(0, 7)}
                    </text>
                  </g>
                );
              })}
            </svg>
          </div>
        )}
      </section>
    </div>
  );
}
