// OctopAI v1.1.1 — BFT Consensus & Byzantine Fault-Tolerance Lab
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { CheckCircle2, ShieldAlert, ShieldCheck, XCircle } from 'lucide-react';
import { Drawer } from '../components/Modal';
import {
  EmptyState,
  ErrorBanner,
  JsonBlock,
  LoadingBlock,
  StatusPill,
} from '../components/Primitives';
import type { NotifyFn } from '../components/ToastHost';
import { api, errorMessage } from '../lib/api';
import {
  armAvatarSrc,
  formatDateTime,
  formatKex,
  hasRole,
  pluralize,
  ringPoint,
  shortHash,
} from '../lib/format';
import type {
  ArmSummary,
  BftBlock,
  BftProposeResponse,
  BftStatusResponse,
  BftVerifyResponse,
  FaultMode,
  OttiMood,
  SlashEvent,
  UserRole,
} from '../lib/types';

interface ConsensusViewProps {
  arms: ArmSummary[];
  userRole: UserRole;
  onSelectArm: (arm: ArmSummary) => void;
  onRefreshAll: () => Promise<void> | void;
  onMoodFlash: (mood: OttiMood) => void;
  notify: NotifyFn;
}

const FAULT_OPTIONS: FaultMode[] = ['none', 'equivocate', 'silent', 'corrupt'];

export function ConsensusView({
  arms,
  userRole,
  onSelectArm,
  onRefreshAll,
  onMoodFlash,
  notify,
}: ConsensusViewProps) {
  const [bft, setBft] = useState<BftStatusResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [errMsg, setErrMsg] = useState<string | null>(null);

  const [topic, setTopic] = useState('fabric/policy-checkpoint');
  const [payload, setPayload] = useState('Approve tiered memory retention threshold v1');
  const [drills, setDrills] = useState<Record<string, FaultMode>>({});
  const [proposing, setProposing] = useState(false);
  const [lastResult, setLastResult] = useState<BftProposeResponse | null>(null);

  const [verifying, setVerifying] = useState(false);
  const [verifyRes, setVerifyRes] = useState<BftVerifyResponse | null>(null);
  const [selectedBlock, setSelectedBlock] = useState<BftBlock | null>(null);
  const [slashDrawerOpen, setSlashDrawerOpen] = useState(false);

  const load = useCallback(async () => {
    try {
      const res = await api.getBftStatus();
      setBft(res);
      setErrMsg(null);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const canPropose = hasRole(userRole, 'operator');

  const applyPreset = (rogueCount: number) => {
    const next: Record<string, FaultMode> = {};
    const pool =
      arms.length > 0
        ? arms.map((a) => ({ id: a.id, status: a.status }))
        : (bft?.validators ?? []).map((v, idx) => ({
            id: v.arm_id ?? v.id ?? `validator-${idx}`,
            status: v.status ?? 'healthy',
          }));
    const healthy = pool.filter((a) => a.status !== 'quarantined');
    for (let i = 0; i < Math.min(rogueCount, healthy.length); i += 1) {
      next[healthy[i].id] = i % 2 === 0 ? 'equivocate' : 'silent';
    }
    setDrills(next);
  };

  const activeDrills = Object.entries(drills).filter(
    (pair): pair is [string, Exclude<FaultMode, 'none'>] => pair[1] !== 'none',
  );

  const handlePropose = async (e: FormEvent) => {
    e.preventDefault();
    if (!topic.trim() || !payload.trim()) {
      setErrMsg('Both topic and payload are required to propose a block.');
      return;
    }
    setErrMsg(null);
    setProposing(true);
    onMoodFlash('thinking');
    try {
      const inject =
        activeDrills.length > 0 ? Object.fromEntries(activeDrills) : undefined;
      const res = await api.proposeBlock({
        topic: topic.trim(),
        payload: payload.trim(),
        ...(inject ? { inject_faults: inject } : {}),
      });
      setLastResult(res);
      if (res.committed) {
        onMoodFlash(res.new_slashes.length > 0 ? 'alert' : 'joy');
        notify({
          title: `Block #${res.block?.height ?? ''} finalized`,
          message:
            res.new_slashes.length > 0
              ? `Quorum held and slashed ${pluralize(res.new_slashes.length, 'faulty arm')}.`
              : 'Signed with Ed25519 quorum certificate and ML-DSA-65.',
          tone: res.new_slashes.length > 0 ? 'warn' : 'good',
          sticker: res.new_slashes.length > 0 ? 'slashed' : 'consensus',
        });
      } else {
        onMoodFlash('alert');
        notify({
          title: 'Round refused (fail-closed)',
          message: 'Quorum was not reached, so no block was finalized.',
          tone: 'bad',
          sticker: 'slashed',
        });
      }
      await Promise.all([load(), Promise.resolve(onRefreshAll())]);
    } catch (err) {
      onMoodFlash('alert');
      setErrMsg(errorMessage(err));
    } finally {
      setProposing(false);
    }
  };

  const handleVerify = async () => {
    setVerifying(true);
    try {
      const res = await api.verifyBft();
      setVerifyRes(res);
      notify({
        title: res.valid ? 'BFT chain verified' : 'BFT verification found issues',
        message: `${pluralize(res.blocks_checked, 'block')} · ${pluralize(res.signatures_verified, 'signature')} checked.`,
        tone: res.valid ? 'good' : 'bad',
        sticker: res.valid ? 'consensus' : 'slashed',
      });
    } catch (err) {
      notify({ title: 'Verification failed', message: errorMessage(err), tone: 'bad' });
    } finally {
      setVerifying(false);
    }
  };

  if (loading && !bft) {
    return <LoadingBlock label="Loading BFT committee and chain…" />;
  }

  const quorum = bft?.quorum;
  const validators: Array<{
    id: string;
    name: string;
    emoji: string;
    status: string;
    fault_mode: FaultMode;
    arm: ArmSummary | null;
  }> =
    arms.length > 0
      ? arms.map((a) => ({
          id: a.id,
          name: a.name,
          emoji: a.emoji,
          status: a.status,
          fault_mode: a.fault_mode,
          arm: a,
        }))
      : (bft?.validators ?? []).map((v, idx) => {
          const id = v.arm_id ?? v.id ?? `validator-${idx}`;
          return {
            id,
            name: v.name ?? id,
            emoji: '',
            status: v.status ?? 'healthy',
            fault_mode: v.fault_mode ?? 'none',
            arm: null,
          };
        });
  const expectedHonest = quorum
    ? validators.length > 0
      ? validators.filter(
          (v) =>
            v.status !== 'quarantined' &&
            v.fault_mode === 'none' &&
            (drills[v.id] ?? 'none') === 'none',
        ).length
      : Math.max(0, quorum.healthy - activeDrills.length)
    : 0;
  const slashes: SlashEvent[] = bft?.slashing_evidence ?? [];

  const reqQuorum = lastResult?.round.quorum_required ?? quorum?.required ?? 0;
  const prevotesValid =
    lastResult?.round.prevotes_valid ??
    lastResult?.round.prevote_count ??
    lastResult?.round.prevotes?.length ??
    null;
  const precommitsValid =
    lastResult?.round.precommits_valid ??
    lastResult?.round.precommit_count ??
    lastResult?.round.precommits?.length ??
    null;

  const phases = [
    {
      id: 'propose',
      label: 'Propose',
      detail: lastResult?.round.proposer_id ?? lastResult?.round.leader_id ?? 'Leader signs',
      failed: false,
    },
    {
      id: 'prevote',
      label: 'Prevote',
      detail: lastResult ? `${prevotesValid ?? '—'} valid` : 'Ed25519 votes',
      failed: Boolean(
        lastResult && prevotesValid !== null && reqQuorum > 0 && prevotesValid < reqQuorum,
      ),
    },
    {
      id: 'precommit',
      label: 'Precommit',
      detail: lastResult ? `${precommitsValid ?? '—'} valid` : 'Quorum lock',
      failed: Boolean(
        lastResult && precommitsValid !== null && reqQuorum > 0 && precommitsValid < reqQuorum,
      ),
    },
    {
      id: 'finalized',
      label: lastResult ? (lastResult.committed ? 'Finalized' : 'Refused') : 'Finalized',
      detail: lastResult
        ? lastResult.committed
          ? `Block #${lastResult.block?.height ?? ''}`
          : 'Failed closed'
        : 'ML-DSA-65 seal',
      failed: Boolean(lastResult && !lastResult.committed),
    },
  ];

  return (
    <div className="space-y-5 octo-view-enter">
      {errMsg ? <ErrorBanner message={errMsg} onRetry={() => void load()} /> : null}

      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Quorum ring */}
        <section className="octo-card p-5 xl:col-span-5 flex flex-col justify-between gap-4">
          <div className="flex items-start justify-between gap-2">
            <div>
              <h2 className="text-base font-bold text-ink">Quorum ring</h2>
              <p className="text-xs text-muted">{bft?.protocol ?? 'OctopAI-BFT'}</p>
            </div>
            <button
              type="button"
              className="octo-btn octo-btn-sm octo-btn-teal"
              onClick={() => void handleVerify()}
              disabled={verifying}
            >
              <ShieldCheck className="h-3.5 w-3.5" />
              {verifying ? 'Verifying…' : 'Verify Full Chain'}
            </button>
          </div>

          <div className="octo-inset p-3 flex items-center justify-center">
            <svg viewBox="0 0 280 280" className="w-64 h-64" role="group" aria-label="BFT validator quorum ring">
              <circle
                cx={140}
                cy={140}
                r={96}
                fill="none"
                stroke={quorum?.can_finalize ? 'var(--teal)' : 'var(--rose)'}
                strokeOpacity={0.35}
                strokeWidth={2}
                strokeDasharray="5 5"
              />
              <text x={140} y={130} textAnchor="middle" fontSize="26" fontWeight="800" fill="var(--ink)" className="font-display">
                {quorum ? `${quorum.healthy}/${quorum.n}` : '—'}
              </text>
              <text x={140} y={150} textAnchor="middle" fontSize="11" fill="var(--ink-muted)">
                {quorum ? `Need ${quorum.required} · f=${quorum.f}` : 'No quorum data'}
              </text>
              <text
                x={140}
                y={168}
                textAnchor="middle"
                fontSize="10.5"
                fontWeight="600"
                fill={quorum?.can_finalize ? 'var(--kelp)' : 'var(--rose)'}
              >
                {quorum ? (quorum.can_finalize ? 'Can finalize' : 'Below quorum') : ''}
              </text>

              {validators.map((arm, idx) => {
                const { dx, dy } = ringPoint(idx, validators.length);
                const x = 140 + dx * 96;
                const y = 140 + dy * 96;
                const drill = drills[arm.id] ?? 'none';
                const ringColor =
                  arm.status === 'quarantined'
                    ? 'var(--rose)'
                    : drill !== 'none' || arm.fault_mode !== 'none'
                      ? 'var(--amber)'
                      : 'var(--kelp)';
                return (
                  <g
                    key={arm.id}
                    role={arm.arm ? 'button' : undefined}
                    tabIndex={arm.arm ? 0 : undefined}
                    aria-label={`Validator ${arm.name}`}
                    onClick={() => {
                      if (arm.arm) onSelectArm(arm.arm);
                    }}
                    onKeyDown={(e) => {
                      if (arm.arm && (e.key === 'Enter' || e.key === ' ')) {
                        e.preventDefault();
                        onSelectArm(arm.arm);
                      }
                    }}
                  >
                    <circle cx={x} cy={y} r={22} fill="var(--bg-surface)" stroke={ringColor} strokeWidth={3} />
                    <image
                      href={armAvatarSrc(arm.id)}
                      x={x - 18}
                      y={y - 18}
                      width={36}
                      height={36}
                      opacity={arm.status === 'quarantined' ? 0.45 : 1}
                    />
                  </g>
                );
              })}
            </svg>
          </div>

          {verifyRes ? (
            <div
              className={`rounded-xl border p-3 text-xs space-y-1 ${
                verifyRes.valid ? 'tone-good' : 'tone-bad'
              }`}
            >
              <div className="flex items-center gap-1.5 font-bold">
                {verifyRes.valid ? <CheckCircle2 className="h-4 w-4" /> : <XCircle className="h-4 w-4" />}
                {verifyRes.valid ? 'Chain proof passed' : 'Chain proof failed'}
              </div>
              <p className="font-mono">
                {pluralize(verifyRes.blocks_checked, 'block')} · {pluralize(verifyRes.signatures_verified, 'signature')} verified
              </p>
              <p className="font-mono opacity-85 truncate">Head: {verifyRes.head_hash}</p>
              {verifyRes.issues.length > 0 ? (
                <ul className="list-disc pl-4 pt-1">
                  {verifyRes.issues.map((issue, i) => (
                    <li key={i}>{issue}</li>
                  ))}
                </ul>
              ) : null}
            </div>
          ) : (
            <div className="flex items-center justify-between text-xs text-muted">
              <span className="font-mono">Height #{bft?.height ?? 0}</span>
              <span className="font-mono">Head {shortHash(bft?.head_hash, 10, 6)}</span>
            </div>
          )}
        </section>

        {/* Propose & Fault Drill */}
        <form onSubmit={handlePropose} className="octo-card p-5 xl:col-span-7 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-base font-bold text-ink">Propose & fault-tolerance drill</h2>
              <p className="text-xs text-muted">
                Inject 1–2 rogue arms to watch slashing and commit, or 3+ to watch fail-closed refusal.
              </p>
            </div>
            <button
              type="button"
              className="octo-btn octo-btn-sm"
              onClick={() => setSlashDrawerOpen(true)}
            >
              <ShieldAlert className="h-3.5 w-3.5 text-[var(--amber)]" />
              Slashing evidence ({slashes.length})
            </button>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label htmlFor="bft-topic" className="octo-label">
                Topic
              </label>
              <input
                id="bft-topic"
                className="octo-input font-mono text-xs"
                value={topic}
                onChange={(e) => setTopic(e.target.value)}
              />
            </div>
            <div className="flex flex-col justify-end">
              <div className="flex flex-wrap gap-1.5">
                <button type="button" className="octo-btn octo-btn-sm" onClick={() => setDrills({})}>
                  Clear
                </button>
                <button type="button" className="octo-btn octo-btn-sm" onClick={() => applyPreset(1)}>
                  1 rogue
                </button>
                <button type="button" className="octo-btn octo-btn-sm" onClick={() => applyPreset(2)}>
                  2 rogue
                </button>
                <button type="button" className="octo-btn octo-btn-sm octo-btn-danger" onClick={() => applyPreset(3)}>
                  3 rogue
                </button>
              </div>
            </div>
          </div>

          <div>
            <label htmlFor="bft-payload" className="octo-label">
              Proposal payload
            </label>
            <textarea
              id="bft-payload"
              className="octo-textarea !min-h-[64px]"
              rows={2}
              value={payload}
              onChange={(e) => setPayload(e.target.value)}
            />
          </div>

          <div>
            <div className="flex items-center justify-between mb-2 text-xs">
              <span className="font-semibold text-secondary">Per-arm round fault override</span>
              {quorum ? (
                <StatusPill tone={expectedHonest >= quorum.required ? 'good' : 'bad'}>
                  {expectedHonest} honest vs {quorum.required} required
                </StatusPill>
              ) : null}
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {validators.map((arm) => {
                const chosen = drills[arm.id] ?? 'none';
                return (
                  <div
                    key={arm.id}
                    className="octo-inset flex items-center justify-between gap-2 px-3 py-2 text-xs"
                  >
                    <span className="font-semibold text-ink truncate">
                      {arm.emoji ? `${arm.emoji} ` : ''}
                      {arm.name}
                      {arm.status === 'quarantined' ? (
                        <span className="ml-1.5 text-[10px] text-[var(--rose)]">(quarantined)</span>
                      ) : null}
                    </span>
                    <select
                      aria-label={`Fault drill for ${arm.name}`}
                      className="octo-select !w-auto !py-1 !px-2 text-xs"
                      value={chosen}
                      disabled={!canPropose || arm.status === 'quarantined'}
                      onChange={(e) =>
                        setDrills((prev) => ({
                          ...prev,
                          [arm.id]: e.target.value as FaultMode,
                        }))
                      }
                    >
                      {FAULT_OPTIONS.map((f) => (
                        <option key={f} value={f}>
                          {f}
                        </option>
                      ))}
                    </select>
                  </div>
                );
              })}
            </div>
          </div>

          <button
            type="submit"
            className="octo-btn octo-btn-primary w-full"
            disabled={!canPropose || proposing}
          >
            <ShieldCheck className="h-4 w-4" />
            {proposing ? 'Running signed round…' : 'Propose & Finalize Block'}
          </button>
          {!canPropose ? (
            <p className="text-[11px] text-muted">Requires operator or admin role.</p>
          ) : null}
        </form>
      </div>

      {/* Phase timeline */}
      <section className="octo-card p-5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="text-base font-bold text-ink">Round phase timeline</h2>
          {lastResult ? (
            <StatusPill tone={lastResult.committed ? 'good' : 'bad'}>
              {lastResult.committed ? 'Committed' : 'Refused — fail closed'}
            </StatusPill>
          ) : (
            <span className="text-xs text-muted">Run a proposal to trace live votes</span>
          )}
        </div>
        <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
          {phases.map((ph, idx) => {
            const done = Boolean(lastResult);
            const failed = done && ph.failed;
            return (
              <div
                key={ph.id}
                className={`octo-panel p-3.5 transition-all ${
                  failed
                    ? 'border-[var(--rose)]'
                    : done
                      ? 'border-[var(--teal)]'
                      : ''
                }`}
              >
                <div className="flex items-center justify-between text-xs text-muted">
                  <span className="font-mono">0{idx + 1}</span>
                  {done ? (
                    failed ? (
                      <XCircle className="h-4 w-4 text-[var(--rose)]" />
                    ) : (
                      <CheckCircle2 className="h-4 w-4 text-[var(--kelp)]" />
                    )
                  ) : null}
                </div>
                <div className="mt-1 font-display text-sm font-bold text-ink">{ph.label}</div>
                <div className="mt-0.5 text-xs text-muted font-mono truncate">{ph.detail}</div>
              </div>
            );
          })}
        </div>
      </section>

      {/* Finalized block explorer */}
      <section className="octo-card p-5 space-y-3">
        <h2 className="text-base font-bold text-ink">Finalized blocks</h2>
        {!bft || bft.recent_blocks.length === 0 ? (
          <EmptyState
            compact
            sticker="consensus"
            title="No blocks finalized yet"
            description="Propose a block above or route a task with BFT consensus enabled to start the signed chain."
          />
        ) : (
          <div className="octo-table-wrap">
            <table className="octo-table">
              <thead>
                <tr>
                  <th>Height</th>
                  <th>Topic</th>
                  <th>Proposer</th>
                  <th>Block hash</th>
                  <th>Parent</th>
                  <th>Time</th>
                </tr>
              </thead>
              <tbody>
                {bft.recent_blocks.map((blk) => {
                  const h = blk.hash ?? blk.block_hash ?? '';
                  return (
                    <tr
                      key={`${blk.height}-${h}`}
                      tabIndex={0}
                      className="cursor-pointer"
                      onClick={() => setSelectedBlock(blk)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' || e.key === ' ') {
                          e.preventDefault();
                          setSelectedBlock(blk);
                        }
                      }}
                    >
                      <td className="font-mono font-bold text-ink tabular">#{blk.height}</td>
                      <td className="text-ink">{blk.topic || '—'}</td>
                      <td className="font-mono text-xs">{blk.proposer_id ?? blk.proposer ?? '—'}</td>
                      <td className="font-mono text-xs">{shortHash(h, 10, 6)}</td>
                      <td className="font-mono text-xs text-muted">
                        {shortHash(blk.prev_hash ?? blk.parent_hash, 8, 4)}
                      </td>
                      <td className="text-muted whitespace-nowrap">
                        {formatDateTime(blk.created_at ?? blk.timestamp)}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* Block detail drawer */}
      <Drawer
        open={Boolean(selectedBlock)}
        title={selectedBlock ? `Block #${selectedBlock.height}` : 'Block'}
        subtitle={selectedBlock?.topic}
        onClose={() => setSelectedBlock(null)}
      >
        {selectedBlock ? <JsonBlock data={selectedBlock} maxHeightClass="max-h-[75vh]" /> : null}
      </Drawer>

      {/* Slashing evidence drawer */}
      <Drawer
        open={slashDrawerOpen}
        title="Slashing evidence"
        subtitle="Cryptographic fault proofs transferred to the slash pool"
        onClose={() => setSlashDrawerOpen(false)}
      >
        {slashes.length === 0 ? (
          <EmptyState
            compact
            sticker="consensus"
            title="No slashing events"
            description="Every validator has behaved honestly so far. Run an equivocation drill to generate a real proof."
          />
        ) : (
          <div className="space-y-3">
            {slashes.map((ev, idx) => {
              const armId = ev.arm_id ?? ev.validator_id ?? 'unknown';
              const amt = ev.slashed_ukex ?? ev.amount_ukex;
              return (
                <div key={ev.id ?? `${armId}-${idx}`} className="octo-panel p-3.5 space-y-1.5 text-xs">
                  <div className="flex items-center justify-between gap-2">
                    <span className="font-bold text-ink">{ev.validator_name ?? ev.arm_name ?? armId}</span>
                    <StatusPill tone="bad">
                      {ev.offense ?? ev.fault_type ?? ev.reason ?? 'slashed'}
                    </StatusPill>
                  </div>
                  <div className="font-mono text-muted">
                    Height #{ev.height ?? '—'} · Slashed {formatKex(amt)}
                  </div>
                  {ev.evidence_hash || ev.evidence_hash_a ? (
                    <div className="font-mono text-[11px] text-muted break-all">
                      Proof: {ev.evidence_hash ?? ev.evidence_hash_a}
                      {ev.evidence_hash_b ? ` vs ${shortHash(ev.evidence_hash_b, 10, 6)}` : ''}
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        )}
      </Drawer>
    </div>
  );
}
