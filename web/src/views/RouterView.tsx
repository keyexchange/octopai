// OctopAI v1.1.1 — Cognitive Task Router Studio View
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { Compass, Eye, Search, Send, ShieldCheck, XCircle } from 'lucide-react';
import {
  CopyButton,
  EmptyState,
  ErrorBanner,
  JsonBlock,
  LoadingBlock,
  StatusPill,
  TabList,
  tabPanelProps,
  type TabDef,
} from '../components/Primitives';
import type { NotifyFn } from '../components/ToastHost';
import { api, errorMessage } from '../lib/api';
import {
  armAvatarSrc,
  clampPct,
  formatDateTime,
  formatKexCompact,
  formatMs,
  formatPct,
  hasRole,
  parseKexToUkex,
  shortHash,
} from '../lib/format';
import {
  CAPABILITY_OPTIONS,
  ROUTER_PROMPT_EXAMPLES,
  ROUTING_STRATEGIES,
} from '../lib/presets';
import type {
  CandidateScore,
  LedgerEntry,
  Mandate,
  OttiMood,
  ProviderRecord,
  RoutingStrategy,
  TaskRecord,
  TaskUsage,
  UserRole,
} from '../lib/types';

interface RouterViewProps {
  userRole: UserRole;
  /** Workspace of the signed-in user; providers are only usable from the default workspace. */
  workspaceId?: string;
  initialCapability?: string;
  onPulseArm: (armId: string) => void;
  onMoodFlash: (mood: OttiMood) => void;
  onRefreshStatus: () => Promise<void> | void;
  notify: NotifyFn;
}

const SCORE_PARTS = [
  { key: 'trust_component', label: 'Trust', color: '#10B981' },
  { key: 'latency_component', label: 'Speed', color: '#06B6D4' },
  { key: 'cost_component', label: 'Cost', color: '#F59E0B' },
  { key: 'capability_component', label: 'Capability', color: '#F06449' },
  { key: 'locality_component', label: 'Locality', color: '#6366F1' },
] as const;

const WATERFALL_STAGES = [
  { key: 'route_ms', label: 'Route', color: '#06B6D4' },
  { key: 'memory_ms', label: 'Memory', color: '#10B981' },
  { key: 'execute_ms', label: 'Execute', color: '#F06449' },
  { key: 'review_ms', label: 'Review', color: '#A855F7' },
  { key: 'bft_ms', label: 'BFT', color: '#6366F1' },
  { key: 'settle_ms', label: 'Settle', color: '#F59E0B' },
] as const;

type ResultTab = 'output' | 'toon' | 'provenance';

const RESULT_TABS: ReadonlyArray<TabDef<ResultTab>> = [
  { id: 'output', label: 'output' },
  { id: 'toon', label: 'TOON' },
  { id: 'provenance', label: 'provenance' },
];

const DEFAULT_WORKSPACE_ID = 'ws_default';

/** How often a running task is looked up again. */
const RUNNING_TASK_POLL_MS = 3000;

/** Random key for one submission. `crypto.randomUUID` is missing on plain-HTTP pages. */
function newIdempotencyKey(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

function taskStatusTone(status: string): 'good' | 'info' | 'warn' | 'bad' {
  if (status === 'completed') return 'good';
  if (status === 'running') return 'info';
  if (status === 'interrupted' || status === 'truncated' || status === 'cancelled') return 'warn';
  return 'bad';
}

function formatTaskRealCost(usage: TaskUsage): string {
  if (usage.real_cost_usd_micros != null) {
    return `$${(usage.real_cost_usd_micros / 1_000_000).toFixed(6)}`;
  }
  if (usage.cost_status === 'partial' && usage.known_cost_usd_micros != null) {
    return `partial (≥$${(usage.known_cost_usd_micros / 1_000_000).toFixed(6)})`;
  }
  return usage.cost_status === 'partial' ? 'partial' : 'unknown';
}

function isMandateActive(m: Mandate): boolean {
  if (m.revoked || (m.status && m.status !== 'active')) return false;
  if (m.expires_at) {
    const exp = Date.parse(m.expires_at);
    if (!Number.isNaN(exp) && exp <= Date.now()) return false;
  }
  return true;
}

export function RouterView({
  userRole,
  workspaceId,
  initialCapability = '',
  onPulseArm,
  onMoodFlash,
  onRefreshStatus,
  notify,
}: RouterViewProps) {
  const [promptText, setPromptText] = useState('');
  const [capability, setCapability] = useState(initialCapability);
  const [strategy, setStrategy] = useState<RoutingStrategy>('balanced');
  const [requireBft, setRequireBft] = useState(true);
  const [reviewAnswer, setReviewAnswer] = useState(false);
  const [compressPayload, setCompressPayload] = useState(true);
  const [runInBackground, setRunInBackground] = useState(false);
  const [maxBudgetKex, setMaxBudgetKex] = useState('0.05');
  const [mandateId, setMandateId] = useState('');
  const [providerId, setProviderId] = useState('');
  const [contextRaw, setContextRaw] = useState('');

  const [mandates, setMandates] = useState<Mandate[]>([]);
  const [providers, setProviders] = useState<ProviderRecord[]>([]);
  const [previewCandidates, setPreviewCandidates] = useState<CandidateScore[]>([]);
  const [inferredCap, setInferredCap] = useState<string | null>(null);
  const [scoredStrategy, setScoredStrategy] = useState<RoutingStrategy | null>(null);
  const [previewBusy, setPreviewBusy] = useState(false);

  const [activeTask, setActiveTask] = useState<TaskRecord | null>(null);
  const [activeSettlement, setActiveSettlement] = useState<LedgerEntry | null>(null);
  const [resultTab, setResultTab] = useState<ResultTab>('output');
  const [tasks, setTasks] = useState<TaskRecord[]>([]);
  const [loadingTasks, setLoadingTasks] = useState(true);
  const [searchQuery, setSearchQuery] = useState('');
  const [dispatching, setDispatching] = useState(false);
  const [cancellingId, setCancellingId] = useState<string | null>(null);
  const [errMsg, setErrMsg] = useState<string | null>(null);
  const inspectSeqRef = useRef(0);
  // Key of a background submission that has not been accepted yet. If its reply is lost, sending
  // the same request again must not start and charge a second task.
  const pendingSubmitRef = useRef<{ request: string; key: string } | null>(null);

  useEffect(() => {
    if (initialCapability) setCapability(initialCapability);
  }, [initialCapability]);

  const loadData = useCallback(async () => {
    try {
      const [taskRes, ledgerRes, provRes] = await Promise.allSettled([
        api.listTasks(50),
        api.getLedgerOverview(),
        api.listProviders(),
      ]);
      if (taskRes.status === 'fulfilled') {
        setTasks(taskRes.value.tasks ?? []);
      } else {
        setErrMsg(errorMessage(taskRes.reason));
      }
      if (ledgerRes.status === 'fulfilled') {
        setMandates((ledgerRes.value.mandates ?? []).filter(isMandateActive));
      }
      if (provRes.status === 'fulfilled') {
        setProviders(
          provRes.value.filter(
            (p) => p.kind === 'openai_compat' || p.kind === 'anthropic' || p.kind === 'gemini',
          ),
        );
      }
    } finally {
      setLoadingTasks(false);
    }
  }, []);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  // Background tasks finish without a request from this view, so look again while any is running.
  const runningTaskId = activeTask?.status === 'running' ? activeTask.id : null;
  const anyRunning = runningTaskId !== null || tasks.some((t) => t.status === 'running');
  useEffect(() => {
    if (!anyRunning) return undefined;
    let stopped = false;
    let timer: number | undefined;
    const poll = async () => {
      const [list, detail] = await Promise.allSettled([
        api.listTasks(50),
        runningTaskId ? api.getTask(runningTaskId) : Promise.resolve(null),
      ]);
      if (stopped) return;
      // A failed lookup is not reported; the next one follows soon.
      if (list.status === 'fulfilled') setTasks(list.value.tasks ?? []);
      if (detail.status === 'fulfilled' && detail.value) {
        const { task } = detail.value;
        setActiveTask((prev) => (prev && prev.id === task.id ? task : prev));
      }
      timer = window.setTimeout(() => void poll(), RUNNING_TASK_POLL_MS);
    };
    timer = window.setTimeout(() => void poll(), RUNNING_TASK_POLL_MS);
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [anyRunning, runningTaskId]);

  const canRoute = hasRole(userRole, 'agent');
  // The node only lets the default workspace use providers an admin registered. Tasks from any
  // other workspace always run on the built-in local kernel, so say that instead of offering
  // an "arm default" that does not apply.
  const providersUnavailable = Boolean(workspaceId) && workspaceId !== DEFAULT_WORKSPACE_ID;

  const handlePreview = async () => {
    if (!promptText.trim()) {
      setErrMsg('Enter a prompt first to preview arm scores.');
      return;
    }
    setErrMsg(null);
    setPreviewBusy(true);
    const parsedBudget = parseKexToUkex(maxBudgetKex);
    try {
      const res = await api.previewRoute({
        prompt: promptText.trim(),
        ...(capability ? { capability } : {}),
        strategy,
        ...(parsedBudget !== null && parsedBudget > 0 ? { max_budget_ukex: parsedBudget } : {}),
      });
      setInferredCap(res.inferred_capability);
      setScoredStrategy(strategy);
      setPreviewCandidates(res.candidates ?? []);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setPreviewBusy(false);
    }
  };

  const handleDispatch = async (e: FormEvent) => {
    e.preventDefault();
    setErrMsg(null);
    if (!promptText.trim()) {
      setErrMsg('Please enter a prompt to route.');
      return;
    }
    const budgetUkex = parseKexToUkex(maxBudgetKex);
    if (budgetUkex === null || budgetUkex <= 0) {
      setErrMsg('Enter a valid positive KEX budget (up to 6 decimal places).');
      return;
    }
    let parsedContext: unknown | null = null;
    if (contextRaw.trim()) {
      try {
        parsedContext = JSON.parse(contextRaw);
      } catch {
        setErrMsg('Optional JSON context is not valid JSON.');
        return;
      }
    }

    setDispatching(true);
    onMoodFlash('thinking');
    const reqPayload = {
      prompt: promptText.trim(),
      ...(capability ? { capability } : {}),
      strategy,
      require_bft: requireBft,
      compress_payload: compressPayload,
      max_budget_ukex: budgetUkex,
      mandate_id: mandateId || null,
      preferred_provider_id: providerId || null,
      context_json: parsedContext,
      ...(reviewAnswer ? { review: true } : {}),
    };
    try {
      if (runInBackground) {
        const request = JSON.stringify(reqPayload);
        if (pendingSubmitRef.current?.request !== request) {
          pendingSubmitRef.current = { request, key: newIdempotencyKey() };
        }
        const res = await api.submitTask(reqPayload, pendingSubmitRef.current.key);
        pendingSubmitRef.current = null;
        const isRunning = res.task.status === 'running';
        inspectSeqRef.current += 1;
        setActiveTask(res.task);
        setActiveSettlement(null);
        setInferredCap(res.task.capability);
        setScoredStrategy(strategy);
        setResultTab('output');
        onPulseArm(res.task.selected_arm_id);
        onMoodFlash('calm');
        notify({
          title: `${isRunning ? 'Queued' : 'Already submitted'} on ${res.task.selected_arm_name ?? 'Unknown'}`,
          message: isRunning
            ? `Task ${res.task.id} is running in the background.`
            : `Task ${res.task.id} has already ended: ${res.task.status.replace(/_/g, ' ')}.`,
          tone: 'info',
          sticker: 'routed',
        });
      } else {
        const res = await api.routeTask(reqPayload);
        // A task opened from history while this one was running must not replace the new result.
        inspectSeqRef.current += 1;
        setActiveTask(res.task);
        setActiveSettlement(res.settlement);
        setPreviewCandidates(res.candidates ?? []);
        setInferredCap(res.task.capability);
        setScoredStrategy(strategy);
        setResultTab('output');
        onPulseArm(res.task.selected_arm_id);
        onMoodFlash(res.task.status === 'completed' ? 'joy' : 'alert');
        notify({
          title:
            res.task.status === 'completed'
              ? `Completed on ${res.task.selected_arm_name ?? 'Unknown'}`
              : `Task ended: ${(res.task.status ?? 'failed').replace(/_/g, ' ')}`,
          message: `${formatMs(res.task.latency_ms)} · ${formatKexCompact(res.task.cost_ukex)}`,
          tone: res.task.status === 'completed' ? 'good' : 'bad',
          sticker: res.task.status === 'completed' ? 'routed' : 'slashed',
        });
      }
      await Promise.all([loadData(), Promise.resolve(onRefreshStatus())]);
    } catch (err) {
      onMoodFlash('alert');
      setErrMsg(errorMessage(err));
    } finally {
      setDispatching(false);
    }
  };

  const handleCancelTask = async (id: string) => {
    setCancellingId(id);
    setErrMsg(null);
    try {
      const res = await api.cancelTask(id);
      setActiveTask((prev) => (prev && prev.id === id ? res.task : prev));
      const status = res.task.status;
      if (status === 'cancelled') {
        notify({
          title: 'Task cancelled',
          message: `Task ${id} stopped and any held escrow was released.`,
          tone: 'warn',
        });
      } else if (status === 'running') {
        notify({
          title: 'Task is still stopping',
          message: `Task ${id} was told to stop but has not ended yet.`,
          tone: 'info',
        });
      } else {
        notify({
          title: 'Task already finished',
          message: `Task ${id} ended before it could be cancelled: ${status.replace(/_/g, ' ')}.`,
          tone: 'info',
        });
      }
      await Promise.all([loadData(), Promise.resolve(onRefreshStatus())]);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setCancellingId(null);
    }
  };

  const inspectTask = async (id: string) => {
    const seq = ++inspectSeqRef.current;
    try {
      const detail = await api.getTask(id);
      if (seq !== inspectSeqRef.current) return;
      setActiveTask(detail.task);
      setActiveSettlement(null);
      if (detail.candidates?.length) setPreviewCandidates(detail.candidates);
      setResultTab('output');
    } catch (err) {
      if (seq !== inspectSeqRef.current) return;
      notify({ title: 'Could not load task', message: errorMessage(err), tone: 'bad' });
    }
  };

  const filteredTasks = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return tasks;
    return tasks.filter(
      (t) =>
        (t.prompt ?? '').toLowerCase().includes(q) ||
        (t.selected_arm_name ?? 'Unknown').toLowerCase().includes(q) ||
        (t.capability ?? '').toLowerCase().includes(q) ||
        (t.id ?? '').toLowerCase().includes(q),
    );
  }, [tasks, searchQuery]);

  const maxCandidateScore = Math.max(
    1,
    ...previewCandidates.map((c) => Math.max(c.total_score, 0.001)),
  );

  const engineName = activeTask?.execution_engine ?? null;
  const isLocalKernel = engineName?.startsWith('local-kernel') ?? false;
  const stageTotal = activeTask
    ? Math.max(
        0.001,
        WATERFALL_STAGES.reduce((acc, s) => acc + Math.max(0, activeTask.stage_timings_ms?.[s.key] ?? 0), 0),
      )
    : 1;
  const hasCustomCapability =
    Boolean(capability) && !CAPABILITY_OPTIONS.some((opt) => opt.id === capability);

  return (
    <div className="space-y-5 octo-view-enter">
      {errMsg ? <ErrorBanner message={errMsg} /> : null}

      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Composer */}
        <form onSubmit={handleDispatch} className="octo-card p-5 xl:col-span-6 space-y-4">
          <div className="flex items-center justify-between gap-2">
            <div>
              <h2 className="text-base font-bold text-ink">Task composer</h2>
              <p className="text-xs text-muted">
                Dry-run scores cost nothing; dispatching reserves a 2-phase KEX escrow.
              </p>
            </div>
            <Compass className="h-5 w-5 text-teal shrink-0" />
          </div>

          <div className="space-y-1.5">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-[11px] font-semibold text-muted">Example input:</span>
              {ROUTER_PROMPT_EXAMPLES.map((ex) => (
                <button
                  key={ex.label}
                  type="button"
                  onClick={() => {
                    setPromptText(ex.prompt);
                    setCapability(ex.capability);
                  }}
                  className="octo-pill hover:border-[var(--border-strong)] transition"
                >
                  {ex.label}
                </button>
              ))}
            </div>
            <label htmlFor="router-prompt" className="octo-label pt-1">
              Prompt
            </label>
            <textarea
              id="router-prompt"
              className="octo-textarea"
              rows={3}
              value={promptText}
              onChange={(e) => setPromptText(e.target.value)}
              placeholder="Describe the task to route across the eight arms…"
            />
          </div>

          {/* 5 routing strategy pills */}
          <div>
            <span className="octo-label">Routing strategy</span>
            <div className="flex flex-wrap gap-1.5" role="radiogroup" aria-label="Routing strategy">
              {ROUTING_STRATEGIES.map((s) => {
                const active = strategy === s.id;
                return (
                  <button
                    key={s.id}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    title={s.hint}
                    onClick={() => setStrategy(s.id)}
                    className={`octo-btn octo-btn-sm ${active ? 'octo-btn-teal' : ''}`}
                  >
                    {s.label}
                  </button>
                );
              })}
            </div>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label htmlFor="router-cap" className="octo-label">
                Capability
              </label>
              <select
                id="router-cap"
                className="octo-select"
                value={capability}
                onChange={(e) => setCapability(e.target.value)}
              >
                {hasCustomCapability ? (
                  <option value={capability}>{capability}</option>
                ) : null}
                {CAPABILITY_OPTIONS.map((opt) => (
                  <option key={opt.id || 'auto'} value={opt.id}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </div>
            <div>
              <label htmlFor="router-budget" className="octo-label">
                Max budget (KEX)
              </label>
              <input
                id="router-budget"
                type="text"
                inputMode="decimal"
                className="octo-input font-mono"
                value={maxBudgetKex}
                onChange={(e) => setMaxBudgetKex(e.target.value)}
              />
            </div>
            <div>
              <label htmlFor="router-mandate" className="octo-label">
                AP2 mandate (optional)
              </label>
              <select
                id="router-mandate"
                className="octo-select"
                value={mandateId}
                onChange={(e) => setMandateId(e.target.value)}
              >
                <option value="">No mandate</option>
                {mandates.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label} ({formatKexCompact(m.max_total_ukex - m.spent_ukex)} left)
                  </option>
                ))}
              </select>
            </div>
            <div>
              <label htmlFor="router-provider" className="octo-label">
                Model provider (optional)
              </label>
              <select
                id="router-provider"
                aria-describedby={providersUnavailable ? 'router-provider-note' : undefined}
                className="octo-select"
                value={providerId}
                onChange={(e) => setProviderId(e.target.value)}
              >
                <option value="">
                  {providersUnavailable
                    ? 'Built-in local kernel'
                    : 'Arm default (or local kernel if unset)'}
                </option>
                {providers.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} ({p.kind})
                  </option>
                ))}
              </select>
              {providersUnavailable ? (
                <p id="router-provider-note" className="mt-1 text-[11px] text-muted">
                  Model providers added by the node admin can only be used from the default
                  workspace. Tasks from your workspace run on the built-in local kernel.
                </p>
              ) : null}
            </div>
          </div>

          <div className="flex flex-wrap gap-4 text-xs">
            <label className="inline-flex items-center gap-2 cursor-pointer text-secondary">
              <input
                type="checkbox"
                checked={requireBft}
                onChange={(e) => setRequireBft(e.target.checked)}
                className="accent-[var(--teal)] h-4 w-4"
              />
              Require BFT consensus
            </label>
            <label className="inline-flex items-center gap-2 cursor-pointer text-secondary">
              <input
                type="checkbox"
                checked={compressPayload}
                onChange={(e) => setCompressPayload(e.target.checked)}
                className="accent-[var(--teal)] h-4 w-4"
              />
              Compress with TOON
            </label>
            <label
              className="inline-flex items-center gap-2 cursor-pointer text-secondary"
              title="Other arms read the answer and approve or reject it (extra model calls; needs a model provider)."
            >
              <input
                type="checkbox"
                checked={reviewAnswer}
                onChange={(e) => setReviewAnswer(e.target.checked)}
                className="accent-[var(--teal)] h-4 w-4"
              />
              Review answer before the vote
            </label>
            <label
              className="inline-flex items-center gap-2 cursor-pointer text-secondary"
              title="Return immediately with a running task ID so you can inspect or cancel it while it runs."
            >
              <input
                type="checkbox"
                checked={runInBackground}
                onChange={(e) => setRunInBackground(e.target.checked)}
                className="accent-[var(--teal)] h-4 w-4"
              />
              Run in background
            </label>
          </div>

          <div>
            <label htmlFor="router-context" className="octo-label">
              JSON context (optional)
            </label>
            <textarea
              id="router-context"
              className="octo-textarea font-mono text-xs !min-h-[60px]"
              rows={2}
              value={contextRaw}
              onChange={(e) => setContextRaw(e.target.value)}
              placeholder='{"region": "edge-west", "priority": "normal"}'
            />
          </div>

          <div className="flex flex-wrap items-center gap-2.5 pt-1">
            <button
              type="button"
              className="octo-btn octo-btn-teal"
              disabled={previewBusy || !promptText.trim()}
              onClick={() => void handlePreview()}
            >
              <Eye className="h-4 w-4" />
              {previewBusy ? 'Scoring…' : 'Preview route'}
            </button>
            <button
              type="submit"
              className="octo-btn octo-btn-primary flex-1"
              disabled={!canRoute || dispatching}
            >
              <Send className="h-4 w-4" />
              {dispatching
                ? runInBackground
                  ? 'Submitting…'
                  : 'Dispatching…'
                : runInBackground
                  ? 'Submit Background Task'
                  : 'Route & Execute Task'}
            </button>
          </div>
          {!canRoute ? (
            <p className="text-[11px] text-muted">
              Dispatching tasks requires the agent, operator, or admin role.
            </p>
          ) : null}
        </form>

        {/* Live Route Preview */}
        <section className="octo-card p-5 xl:col-span-6 flex flex-col gap-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-base font-bold text-ink">Arm score breakdown</h2>
              <p className="text-xs text-muted">
                {inferredCap
                  ? `Scored for capability: ${inferredCap} · strategy: ${(scoredStrategy ?? strategy).replace(/_/g, ' ')}`
                  : 'Preview a route or dispatch a task to compare all arms.'}
              </p>
            </div>
            <div className="flex flex-wrap gap-2 text-[11px] text-muted">
              {SCORE_PARTS.map((p) => (
                <span key={p.key} className="inline-flex items-center gap-1">
                  <span className="h-2 w-2 rounded-xs" style={{ backgroundColor: p.color }} />
                  {p.label}
                </span>
              ))}
            </div>
          </div>

          {previewCandidates.length === 0 ? (
            <div className="flex-1 flex items-center">
              <div className="w-full">
                <EmptyState
                  compact
                  sticker="routed"
                  title="No route scored yet"
                  description="Click Preview route to run a zero-cost dry-run across trust, speed, cost, capability, and locality."
                />
              </div>
            </div>
          ) : (
            <div className="space-y-2.5">
              {previewCandidates.map((c, idx) => (
                <div
                  key={c.arm_id}
                  className={`octo-inset p-2.5 ${!c.eligible ? 'opacity-60' : ''}`}
                >
                  <div className="flex items-center justify-between gap-2 text-xs mb-1.5">
                    <div className="flex items-center gap-2 min-w-0">
                      <img
                        src={armAvatarSrc(c.arm_id)}
                        alt=""
                        className="h-6 w-6 rounded-full shrink-0"
                      />
                      <span className="font-semibold text-ink truncate">{c.arm_name}</span>
                      {idx === 0 && c.eligible ? (
                        <StatusPill tone="good">Top pick</StatusPill>
                      ) : null}
                      {!c.eligible ? (
                        <StatusPill tone="bad">{c.exclusion_reason || 'Excluded'}</StatusPill>
                      ) : null}
                    </div>
                    <span className="font-mono font-bold text-ink tabular">
                      {c.total_score.toFixed(3)}
                    </span>
                  </div>
                  <div className="h-2.5 w-full rounded-full bg-[var(--bg-subtle)] overflow-hidden flex">
                    {SCORE_PARTS.map((part) => {
                      const seg = Math.max(0, c[part.key] ?? 0);
                      const widthPct = clampPct((seg / maxCandidateScore) * 100);
                      return (
                        <div
                          key={part.key}
                          title={`${part.label}: ${seg.toFixed(3)}`}
                          style={{ width: `${widthPct}%`, backgroundColor: part.color }}
                        />
                      );
                    })}
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>
      </div>

      {/* Active Task Result */}
      {activeTask ? (
        <section className="octo-card p-5 space-y-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex items-center gap-3">
              <img
                src={armAvatarSrc(activeTask.selected_arm_id)}
                alt={activeTask.selected_arm_name ?? 'Unknown'}
                className="h-12 w-12 rounded-2xl"
              />
              <div>
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-base font-bold text-ink">
                    {activeTask.selected_arm_name ?? 'Unknown'}
                  </h2>
                  <StatusPill tone={taskStatusTone(activeTask.status)}>
                    {(activeTask.status ?? 'unknown').replace(/_/g, ' ')}
                  </StatusPill>
                  {engineName ? (
                    <StatusPill tone={isLocalKernel ? 'info' : 'coral'}>
                      {isLocalKernel ? 'Local kernel' : 'External provider'} · {engineName}
                    </StatusPill>
                  ) : (
                    <StatusPill tone="neutral">Engine not recorded</StatusPill>
                  )}
                  {activeTask.bft_height != null ? (
                    <StatusPill tone="indigo">
                      <ShieldCheck className="h-3 w-3" />
                      BFT #{activeTask.bft_height}
                    </StatusPill>
                  ) : null}
                  {activeTask.review && activeTask.review.status !== 'not_requested' ? (
                    <StatusPill
                      tone={
                        activeTask.review.status === 'approved'
                          ? 'good'
                          : activeTask.review.status === 'rejected'
                            ? 'bad'
                            : activeTask.review.status === 'inconclusive'
                              ? 'warn'
                              : 'neutral'
                      }
                    >
                      Review: {activeTask.review.status.replace(/_/g, ' ')}
                    </StatusPill>
                  ) : null}
                  {activeTask.usage && activeTask.usage.cost_status !== 'no_external_calls' ? (
                    <StatusPill tone="neutral">
                      Real cost: {formatTaskRealCost(activeTask.usage)}
                    </StatusPill>
                  ) : null}
                  {activeTask.compression_saved_pct != null ? (
                    <StatusPill tone="neutral">
                      Saved {formatPct(activeTask.compression_saved_pct)}
                    </StatusPill>
                  ) : null}
                </div>
                <p className="mt-0.5 text-xs text-muted font-mono">
                  {activeTask.id} · {formatMs(activeTask.latency_ms)} · {formatKexCompact(activeTask.cost_ukex)}
                </p>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {activeTask.status === 'running' && canRoute ? (
                <button
                  type="button"
                  className="octo-btn octo-btn-danger octo-btn-sm"
                  disabled={cancellingId === activeTask.id}
                  onClick={() => void handleCancelTask(activeTask.id)}
                >
                  <XCircle className="h-3.5 w-3.5" />
                  {cancellingId === activeTask.id ? 'Cancelling…' : 'Cancel Task'}
                </button>
              ) : null}
              <TabList
                idBase="router-result"
                label="Task result"
                tabs={RESULT_TABS}
                active={resultTab}
                onChange={setResultTab}
                tabClassName="octo-tab capitalize"
              />
            </div>
          </div>

          {/* 5-stage waterfall bar */}
          <div className="octo-inset p-3 space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <span className="font-semibold text-secondary">Stage waterfall</span>
              <span className="font-mono text-muted tabular">
                Total {formatMs(activeTask.latency_ms)}
              </span>
            </div>
            <div className="h-3 w-full rounded-full overflow-hidden flex bg-[var(--bg-subtle)]">
              {WATERFALL_STAGES.map((st) => {
                const ms = Math.max(0, activeTask.stage_timings_ms?.[st.key] ?? 0);
                return (
                  <div
                    key={st.key}
                    title={`${st.label}: ${formatMs(ms)}`}
                    style={{
                      width: `${clampPct((ms / stageTotal) * 100)}%`,
                      backgroundColor: st.color,
                    }}
                  />
                );
              })}
            </div>
            <div className="flex flex-wrap gap-3 text-[11px] font-mono text-muted">
              {WATERFALL_STAGES.map((st) => (
                <span key={st.key} className="inline-flex items-center gap-1">
                  <span className="h-2 w-2 rounded-xs" style={{ backgroundColor: st.color }} />
                  {st.label} {formatMs(activeTask.stage_timings_ms?.[st.key] ?? 0)}
                </span>
              ))}
            </div>
          </div>

          {resultTab === 'output' ? (
            <div className="space-y-2" {...tabPanelProps('router-result', 'output')}>
              {activeTask.error ? (
                <ErrorBanner title="Task error" message={activeTask.error} />
              ) : null}
              {activeTask.output_text || !activeTask.error ? (
                <div className="octo-inset p-4 text-sm text-ink whitespace-pre-wrap leading-relaxed">
                  {activeTask.output_text || 'No text output returned.'}
                </div>
              ) : null}
              {activeTask.review && activeTask.review.status !== 'not_requested' ? (
                <div className="octo-inset p-3 space-y-1.5 text-xs">
                  <div className="font-semibold text-secondary">
                    Review: {activeTask.review.status.replace(/_/g, ' ')}
                  </div>
                  {activeTask.review.reason ? <p className="text-muted">{activeTask.review.reason}</p> : null}
                  {(activeTask.review.reviews ?? []).map((r) => (
                    <p key={r.id} className="text-secondary">
                      <span className="font-semibold">{r.reviewer_arm_name}</span> ({r.job.replace(/_/g, ' ')}):{' '}
                      <span className={r.verdict === 'reject' ? 'text-[var(--coral)]' : ''}>{r.verdict}</span> —{' '}
                      {r.reason}
                    </p>
                  ))}
                  {activeTask.review.warning ? <p className="text-muted">{activeTask.review.warning}</p> : null}
                </div>
              ) : null}
            </div>
          ) : resultTab === 'toon' ? (
            <div className="space-y-2" {...tabPanelProps('router-result', 'toon')}>
              <div className="flex justify-end">
                <CopyButton text={activeTask.output_toon} label="Copy TOON" />
              </div>
              <JsonBlock data={activeTask.output_toon || 'No TOON payload produced.'} />
            </div>
          ) : (
            <div
              className="grid grid-cols-1 gap-3 md:grid-cols-2 text-xs"
              {...tabPanelProps('router-result', 'provenance')}
            >
              <div className="octo-inset p-3 space-y-1">
                <div className="text-muted">Provenance hash (BLAKE3)</div>
                <div className="font-mono text-ink break-all">{activeTask.provenance_hash}</div>
              </div>
              <div className="octo-inset p-3 space-y-1">
                <div className="text-muted">ML-DSA-65 fingerprint</div>
                <div className="font-mono text-ink break-all">{activeTask.pq_sig_fingerprint}</div>
              </div>
              <div className="octo-inset p-3 space-y-1 md:col-span-2">
                <div className="flex items-center justify-between">
                  <span className="text-muted">Ed25519 signature</span>
                  <CopyButton text={activeTask.ed25519_sig} label="Copy sig" />
                </div>
                <div className="font-mono text-ink break-all">{activeTask.ed25519_sig}</div>
              </div>
              {activeTask.bft_commit_hash ? (
                <div className="octo-inset p-3 space-y-1 md:col-span-2">
                  <div className="text-muted">BFT commit hash (height #{activeTask.bft_height})</div>
                  <div className="font-mono text-ink break-all">{activeTask.bft_commit_hash}</div>
                </div>
              ) : null}
              {activeTask.integrity ? (
                <div className="octo-inset p-3 space-y-1 md:col-span-2">
                  <div className="text-muted">Integrity vs. answer quality</div>
                  <div className="text-ink">
                    Signed: {activeTask.integrity.signed ? 'Yes' : 'No'} · Reviewed:{' '}
                    {activeTask.integrity.reviewed ? 'Yes' : 'No'} · BFT includes reviews:{' '}
                    {activeTask.integrity.bft_payload_includes_reviews ? 'Yes' : 'No'}
                  </div>
                  {activeTask.integrity.meaning ? (
                    <div className="text-muted">{activeTask.integrity.meaning}</div>
                  ) : null}
                </div>
              ) : null}
              {activeTask.arm_brief || activeTask.model ? (
                <div className="octo-inset p-3 space-y-1">
                  <div className="text-muted">Arm brief &amp; execution model</div>
                  <div className="font-mono text-ink break-all">
                    {activeTask.arm_brief ? `brief v${activeTask.arm_brief.version}` : 'brief —'} ·{' '}
                    {activeTask.model
                      ? `${activeTask.model.source}${activeTask.model.model ? ` (${activeTask.model.model})` : ''}`
                      : 'local'}
                  </div>
                </div>
              ) : null}
              {activeTask.usage ? (
                <div className="octo-inset p-3 space-y-1">
                  <div className="text-muted">Real provider usage &amp; cost</div>
                  <div className="text-ink tabular">
                    Calls: {activeTask.usage.model_calls} · Input:{' '}
                    {activeTask.usage.input_tokens != null ? activeTask.usage.input_tokens : 'unknown'}{' '}
                    · Output:{' '}
                    {activeTask.usage.output_tokens != null ? activeTask.usage.output_tokens : 'unknown'}{' '}
                    · Cost: {formatTaskRealCost(activeTask.usage)}
                  </div>
                </div>
              ) : null}
              {activeSettlement ? (
                <div className="md:col-span-2 space-y-1">
                  <div className="text-muted font-semibold">Settlement receipt</div>
                  <JsonBlock data={activeSettlement} maxHeightClass="max-h-44" />
                </div>
              ) : null}
            </div>
          )}
        </section>
      ) : null}

      {/* Task History */}
      <section className="octo-card p-5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-base font-bold text-ink">Task history</h2>
            <p className="text-xs text-muted">Click any task to inspect its output and signatures.</p>
          </div>
          <div className="relative w-full sm:w-64">
            <Search className="h-3.5 w-3.5 text-muted absolute left-3 top-1/2 -translate-y-1/2" />
            <input
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Filter tasks…"
              aria-label="Filter tasks"
              className="octo-input !pl-8"
            />
          </div>
        </div>

        {loadingTasks && tasks.length === 0 ? (
          <LoadingBlock label="Loading task history…" />
        ) : filteredTasks.length === 0 ? (
          <EmptyState
            compact
            mood="cozy"
            title={tasks.length === 0 ? 'No runs yet' : 'No matching tasks'}
            description={
              tasks.length === 0
                ? 'Routed tasks and their signed receipts will appear here.'
                : 'Try clearing your search filter.'
            }
          />
        ) : (
          <div className="octo-table-wrap">
            <table className="octo-table">
              <thead>
                <tr>
                  <th>Prompt</th>
                  <th>Arm</th>
                  <th>Engine</th>
                  <th>Status</th>
                  <th>Latency</th>
                  <th>Cost</th>
                  <th>BFT</th>
                  <th>Time</th>
                  <th scope="col"><span className="sr-only">Actions</span></th>
                </tr>
              </thead>
              <tbody>
                {filteredTasks.map((t) => (
                  <tr
                    key={t.id}
                    tabIndex={0}
                    onClick={() => void inspectTask(t.id)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault();
                        void inspectTask(t.id);
                      }
                    }}
                    className="cursor-pointer"
                  >
                    <td className="max-w-xs truncate font-medium text-ink" title={t.prompt ?? ''}>
                      {t.prompt ?? ''}
                    </td>
                    <td className="whitespace-nowrap">{t.selected_arm_name ?? 'Unknown'}</td>
                    <td className="font-mono text-xs text-muted whitespace-nowrap">
                      {shortHash(t.execution_engine ?? '', 20, 4)}
                    </td>
                    <td>
                      <StatusPill tone={taskStatusTone(t.status)}>
                        {(t.status ?? 'unknown').replace(/_/g, ' ')}
                      </StatusPill>
                    </td>
                    <td className="font-mono tabular whitespace-nowrap">{formatMs(t.latency_ms)}</td>
                    <td className="font-mono tabular whitespace-nowrap">
                      {formatKexCompact(t.cost_ukex)}
                    </td>
                    <td className="font-mono tabular whitespace-nowrap">
                      {t.bft_height != null ? `#${t.bft_height}` : '—'}
                    </td>
                    <td className="text-muted whitespace-nowrap">{formatDateTime(t.created_at)}</td>
                    <td className="text-right whitespace-nowrap">
                      {t.status === 'running' && canRoute ? (
                        <button
                          type="button"
                          className="octo-btn octo-btn-danger octo-btn-sm"
                          disabled={cancellingId === t.id}
                          onClick={(e) => {
                            e.stopPropagation();
                            void handleCancelTask(t.id);
                          }}
                        >
                          {cancellingId === t.id ? 'Cancelling…' : 'Cancel'}
                        </button>
                      ) : null}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
