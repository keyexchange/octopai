// OctopAI v2.0.0 — Slide-over Arm Inspector Drawer
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useEffect, useState } from 'react';
import { RotateCcw, ShieldAlert, Zap } from 'lucide-react';
import { api, errorMessage } from '../lib/api';
import {
  armAvatarSrc,
  armStatusLabel,
  armStatusTone,
  clampPct,
  formatDateTime,
  formatKex,
  formatKexCompact,
  formatMs,
  hasRole,
  passRateTone,
  safeHexColor,
  shortHash,
} from '../lib/format';
import type { ArmSummary, FaultMode, UserRole } from '../lib/types';
import { Drawer } from './Modal';
import { CopyButton, StatusPill } from './Primitives';
import type { NotifyFn } from './ToastHost';

interface ArmInspectorDrawerProps {
  arm: ArmSummary | null;
  userRole: UserRole;
  onClose: () => void;
  onUpdated: () => Promise<void> | void;
  onRouteWithCapability?: (capability: string) => void;
  notify: NotifyFn;
}

const FAULT_MODES: ReadonlyArray<{ id: FaultMode; label: string; hint: string }> = [
  { id: 'none', label: 'None (honest)', hint: 'Normal signed voting and task execution' },
  { id: 'equivocate', label: 'Equivocate', hint: 'Signs conflicting votes; triggers slashing' },
  { id: 'silent', label: 'Silent', hint: 'Withholds votes during consensus rounds' },
  { id: 'corrupt', label: 'Corrupt', hint: 'Sends malformed or invalid vote signatures' },
];

export function ArmInspectorDrawer({
  arm,
  userRole,
  onClose,
  onUpdated,
  onRouteWithCapability,
  notify,
}: ArmInspectorDrawerProps) {
  const [faultMode, setFaultMode] = useState<FaultMode>('none');
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (arm) setFaultMode(arm.fault_mode);
  }, [arm]);

  const canInjectFault = hasRole(userRole, 'operator');
  const canRehabilitate = hasRole(userRole, 'admin');

  const applyFault = async (rehabilitate = false) => {
    if (!arm) return;
    setBusy(true);
    try {
      const nextMode: FaultMode = rehabilitate ? 'none' : faultMode;
      await api.setArmFault(arm.id, {
        fault_mode: nextMode,
        ...(rehabilitate ? { rehabilitate: true } : {}),
      });
      notify({
        title: rehabilitate
          ? `${arm.name} rehabilitated`
          : `${arm.name} fault mode set to ${nextMode}`,
        message: rehabilitate
          ? 'Quarantine cleared and circuit breaker reset.'
          : nextMode === 'none'
            ? 'Arm returned to honest operation.'
            : 'Active on the next BFT round involving this arm.',
        tone: rehabilitate || nextMode === 'none' ? 'good' : 'warn',
        sticker: rehabilitate || nextMode === 'none' ? 'consensus' : 'slashed',
      });
      await onUpdated();
    } catch (err) {
      notify({
        title: 'Could not update arm',
        message: errorMessage(err),
        tone: 'bad',
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <Drawer
      open={Boolean(arm)}
      title={arm ? `${arm.emoji} ${arm.name}` : 'Arm Inspector'}
      subtitle={arm ? `${arm.specialty} · ${arm.tier} tier` : undefined}
      onClose={onClose}
    >
      {arm ? (
        <div className="space-y-5">
          <div className="octo-panel flex items-center gap-4 p-4">
            <img
              src={armAvatarSrc(arm.id)}
              alt={`${arm.name} avatar`}
              width={68}
              height={68}
              className="h-17 w-17 shrink-0 rounded-2xl"
              style={{ boxShadow: `0 0 0 2px ${safeHexColor(arm.accent)}44` }}
            />
            <div className="min-w-0 flex-1 space-y-1.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <StatusPill tone={armStatusTone(arm.status)}>{armStatusLabel(arm.status)}</StatusPill>
                <StatusPill tone={arm.circuit_state === 'closed' ? 'info' : 'warn'}>
                  Circuit: {arm.circuit_state.replace('_', ' ')}
                </StatusPill>
                {arm.fault_mode !== 'none' ? (
                  <StatusPill tone="bad">Drill: {arm.fault_mode}</StatusPill>
                ) : null}
              </div>
              <p className="text-xs font-mono text-muted truncate">{arm.id}</p>
              <p className="text-xs text-muted">
                Last active: {arm.last_active_at ? formatDateTime(arm.last_active_at) : 'No runs yet'}
              </p>
            </div>
          </div>

          {/* Trust & metrics */}
          <div className="space-y-3">
            <div>
              <div className="mb-1 flex items-center justify-between text-xs">
                <span className="font-semibold text-secondary">Trust score</span>
                <span
                  data-metric="arm-trust"
                  data-bind-color="pass_rate"
                  className={`font-mono font-bold tabular metric-${passRateTone(arm.trust_score)}`}
                >
                  {(arm.trust_score * 100).toFixed(1)}%
                </span>
              </div>
              <div className="octo-meter">
                <div
                  className="octo-meter-fill"
                  style={{
                    width: `${clampPct(arm.trust_score * 100)}%`,
                    backgroundColor: safeHexColor(arm.accent),
                  }}
                />
              </div>
            </div>

            <div className="grid grid-cols-2 gap-2.5 text-xs">
              <div className="octo-inset p-3">
                <div className="text-muted">Wallet balance</div>
                <div className="mt-0.5 font-mono font-bold text-ink tabular">
                  {formatKex(arm.balance_ukex)}
                </div>
                <div className="mt-0.5 font-mono text-[11px] text-muted truncate">{arm.wallet_id}</div>
              </div>
              <div className="octo-inset p-3">
                <div className="text-muted">Bonded BFT stake</div>
                <div className="mt-0.5 font-mono font-bold text-ink tabular">
                  {formatKex(arm.stake_ukex)}
                </div>
                <div className="mt-0.5 text-[11px] text-muted">
                  Base fee {formatKexCompact(arm.base_cost_ukex)}
                </div>
              </div>
              <div className="octo-inset p-3">
                <div className="text-muted">Average latency</div>
                <div className="mt-0.5 font-mono font-bold text-ink tabular">
                  {formatMs(arm.avg_latency_ms)}
                </div>
              </div>
              <div className="octo-inset p-3">
                <div className="text-muted">Tasks (done / failed)</div>
                <div className="mt-0.5 font-mono font-bold text-ink tabular">
                  {arm.tasks_completed} / {arm.tasks_failed}
                </div>
              </div>
            </div>
          </div>

          {/* Capabilities */}
          <div>
            <h3 className="text-xs font-semibold text-secondary mb-2">Capabilities</h3>
            <div className="flex flex-wrap gap-1.5">
              {arm.capabilities.map((cap) => (
                <button
                  key={cap}
                  type="button"
                  onClick={() => {
                    if (onRouteWithCapability) {
                      onRouteWithCapability(cap);
                      onClose();
                    }
                  }}
                  className="octo-pill tone-info hover:brightness-110 transition"
                  title="Open Router with this capability"
                >
                  <Zap className="h-3 w-3" />
                  {cap}
                </button>
              ))}
            </div>
          </div>

          {/* Cryptographic identity */}
          <div className="space-y-2.5">
            <h3 className="text-xs font-semibold text-secondary">Identity & Ed25519 key</h3>
            <div className="octo-inset p-3 space-y-2 text-xs">
              <div className="flex items-center justify-between gap-2">
                <div className="min-w-0">
                  <div className="text-[11px] text-muted">DID</div>
                  <div className="font-mono text-ink truncate" title={arm.did}>
                    {shortHash(arm.did, 16, 8)}
                  </div>
                </div>
                <CopyButton text={arm.did} label="Copy DID" />
              </div>
              <div className="flex items-center justify-between gap-2 border-t border-[var(--border)] pt-2">
                <div className="min-w-0">
                  <div className="text-[11px] text-muted">Public key (hex)</div>
                  <div className="font-mono text-ink truncate" title={arm.public_key_hex}>
                    {shortHash(arm.public_key_hex, 14, 8)}
                  </div>
                </div>
                <CopyButton text={arm.public_key_hex} label="Copy key" />
              </div>
            </div>
          </div>

          {/* Fault-mode drill */}
          <div className="octo-panel p-4 space-y-3">
            <div className="flex items-center gap-2">
              <ShieldAlert className="h-4 w-4 text-[var(--amber)]" />
              <h3 className="text-xs font-bold text-ink">Byzantine fault drill</h3>
            </div>
            <p className="text-xs text-muted leading-relaxed">
              Test real fault detection and slashing on this arm. Equivocating arms are caught by
              the quorum, slashed to the slash pool, and quarantined.
            </p>
            <div>
              <label htmlFor="arm-fault-select" className="octo-label">
                Fault mode
              </label>
              <select
                id="arm-fault-select"
                className="octo-select"
                value={faultMode}
                disabled={!canInjectFault || busy}
                onChange={(e) => setFaultMode(e.target.value as FaultMode)}
              >
                {FAULT_MODES.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label} — {m.hint}
                  </option>
                ))}
              </select>
            </div>
            <div className="flex flex-wrap gap-2">
              <button
                type="button"
                className="octo-btn octo-btn-teal flex-1"
                disabled={!canInjectFault || busy || faultMode === arm.fault_mode}
                onClick={() => applyFault(false)}
              >
                {busy ? 'Applying…' : 'Apply fault mode'}
              </button>
              {canRehabilitate && (arm.status === 'quarantined' || arm.circuit_state !== 'closed' || arm.fault_mode !== 'none') ? (
                <button
                  type="button"
                  className="octo-btn octo-btn-primary"
                  disabled={busy}
                  onClick={() => applyFault(true)}
                >
                  <RotateCcw className="h-3.5 w-3.5" />
                  Rehabilitate
                </button>
              ) : null}
            </div>
            {!canInjectFault ? (
              <p className="text-[11px] text-muted">Requires operator or admin role.</p>
            ) : null}
          </div>
        </div>
      ) : null}
    </Drawer>
  );
}
