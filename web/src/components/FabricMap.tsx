// OctopAI v1.1.1 — Interactive animated 8-arm SVG Cognitive Fabric
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import {
  armAvatarSrc,
  armStatusLabel,
  clampPct,
  ottiMoodSrc,
  ringPoint,
  safeHexColor,
} from '../lib/format';
import type { ArmSummary, OttiMood, QuorumInfo } from '../lib/types';
import { EmptyState } from './Primitives';

interface FabricMapProps {
  arms: ArmSummary[];
  quorum: QuorumInfo | null;
  mood: OttiMood;
  activeArmIds: ReadonlySet<string>;
  selectedArmId: string | null;
  onSelectArm: (arm: ArmSummary) => void;
}

const CX = 360;
const CY = 272;
const RX = 240;
const RY = 178;
const NODE_R = 32;
const TRUST_R = 37;
const TRUST_CIRC = 2 * Math.PI * TRUST_R;

function statusStroke(status: ArmSummary['status']): string {
  switch (status) {
    case 'healthy':
      return 'var(--kelp)';
    case 'busy':
      return 'var(--teal)';
    case 'degraded':
      return 'var(--amber)';
    case 'quarantined':
      return 'var(--rose)';
  }
}

export function FabricMap({
  arms,
  quorum,
  mood,
  activeArmIds,
  selectedArmId,
  onSelectArm,
}: FabricMapProps) {
  if (arms.length === 0) {
    return (
      <EmptyState
        title="No arms reported yet"
        description="Once the node returns its arm roster, Otti and all autonomous arms appear here."
        mood="thinking"
      />
    );
  }

  const moodLabel: Record<OttiMood, string> = {
    calm: 'Calm & ready',
    thinking: 'Routing…',
    joy: 'Settled!',
    alert: 'Attention needed',
    cozy: 'Quiet fabric',
  };

  const centerLabel = quorum
    ? `Otti · ${quorum.healthy}/${quorum.n} · ${moodLabel[mood]}`
    : moodLabel[mood];
  // Size the pill to its text (about 6 px per character at 10.5 px) so long labels stay inside.
  const centerPillWidth = Math.max(128, Math.round(centerLabel.length * 6) + 24);

  return (
    <div className="relative w-full overflow-hidden rounded-2xl bg-[var(--bg-inset)] border border-[var(--border)]">
      <div
        className="octo-ambient-glow pointer-events-none absolute inset-0 opacity-85"
        aria-hidden="true"
      />
      <svg
        viewBox="0 0 720 536"
        className="relative z-10 block h-auto w-full select-none"
        role="group"
        aria-label="Interactive cognitive fabric map"
      >
        <defs>
          <radialGradient id="fabric-core-glow" cx="50%" cy="50%" r="50%">
            <stop offset="0%" stopColor="var(--teal)" stopOpacity="0.28" />
            <stop offset="55%" stopColor="var(--coral)" stopOpacity="0.1" />
            <stop offset="100%" stopColor="var(--teal)" stopOpacity="0" />
          </radialGradient>
        </defs>

        {/* Subtle drafting rings */}
        <circle cx={CX} cy={CY} r={118} fill="url(#fabric-core-glow)" />
        <ellipse
          cx={CX}
          cy={CY}
          rx={RX * 0.56}
          ry={RY * 0.56}
          fill="none"
          stroke="var(--border)"
          strokeDasharray="3 6"
        />
        <ellipse
          cx={CX}
          cy={CY}
          rx={RX}
          ry={RY}
          fill="none"
          stroke="var(--border)"
          strokeWidth="1"
        />
        <line x1={60} y1={CY} x2={660} y2={CY} stroke="var(--grid-line)" strokeWidth="1" />
        <line x1={CX} y1={20} x2={CX} y2={516} stroke="var(--grid-line)" strokeWidth="1" />

        {/* Organic curved tentacles from Otti to each arm */}
        {arms.map((arm, idx) => {
          const { dx, dy } = ringPoint(idx, arms.length);
          const tx = CX + dx * RX;
          const ty = CY + dy * RY;
          // Perpendicular gentle S-curve offset
          const bend = idx % 2 === 0 ? 34 : -34;
          const px = -dy * bend;
          const py = dx * bend;
          const c1x = CX + dx * RX * 0.34 + px;
          const c1y = CY + dy * RY * 0.34 + py;
          const c2x = CX + dx * RX * 0.68 - px * 0.65;
          const c2y = CY + dy * RY * 0.68 - py * 0.65;
          const d = `M ${CX} ${CY} C ${c1x.toFixed(1)} ${c1y.toFixed(1)}, ${c2x.toFixed(1)} ${c2y.toFixed(1)}, ${tx.toFixed(1)} ${ty.toFixed(1)}`;
          const accent = safeHexColor(arm.accent);
          const isActive = activeArmIds.has(arm.id);
          const isSelected = selectedArmId === arm.id;
          const isQuarantined = arm.status === 'quarantined';

          return (
            <g key={`link-${arm.id}`}>
              <path
                d={d}
                fill="none"
                stroke={isQuarantined ? 'var(--rose)' : accent}
                strokeOpacity={isQuarantined ? 0.22 : isActive || isSelected ? 0.42 : 0.18}
                strokeWidth={isActive || isSelected ? 10 : 6}
                strokeLinecap="round"
              />
              <path
                d={d}
                fill="none"
                stroke={isQuarantined ? 'var(--rose)' : accent}
                strokeOpacity={isQuarantined ? 0.55 : 0.68}
                strokeWidth={isActive ? 2.8 : 1.8}
                strokeLinecap="round"
                strokeDasharray={isQuarantined ? '4 8' : undefined}
                className={!isQuarantined ? 'octo-tentacle-flow' : undefined}
              />
              {isActive ? (
                <path
                  d={d}
                  fill="none"
                  stroke="#FFFFFF"
                  strokeWidth={4.2}
                  strokeLinecap="round"
                  className="octo-tentacle-pulse"
                />
              ) : null}
            </g>
          );
        })}

        {/* Center Otti */}
        <g transform={`translate(${CX} ${CY})`}>
          <circle
            r={66}
            fill="var(--bg-surface)"
            stroke={mood === 'alert' ? 'var(--amber)' : 'var(--teal)'}
            strokeOpacity={0.45}
            strokeWidth={2}
          />
          <image
            href={ottiMoodSrc(mood)}
            x={-58}
            y={-58}
            width={116}
            height={116}
            className="octo-breathe"
            aria-hidden="true"
          />
          <g transform="translate(0 74)">
            <rect
              x={-centerPillWidth / 2}
              y={-12}
              width={centerPillWidth}
              height={24}
              rx={12}
              fill="var(--bg-surface)"
              stroke="var(--border-strong)"
            />
            <text
              textAnchor="middle"
              y={4}
              fontSize="10.5"
              fontWeight="600"
              fill="var(--ink)"
            >
              {centerLabel}
            </text>
          </g>
        </g>

        {/* Arm nodes */}
        {arms.map((arm, idx) => {
          const { dx, dy } = ringPoint(idx, arms.length);
          const x = CX + dx * RX;
          const y = CY + dy * RY;
          const accent = safeHexColor(arm.accent);
          const trustRatio = clampPct(arm.trust_score * 100) / 100;
          const dashOffset = TRUST_CIRC * (1 - trustRatio);
          const isSelected = selectedArmId === arm.id;
          const isActive = activeArmIds.has(arm.id);
          const labelBelow = dy >= -0.2;
          const labelY = labelBelow ? y + 54 : y - 62;

          return (
            <g
              key={arm.id}
              role="button"
              tabIndex={0}
              aria-label={`Inspect ${arm.name}, ${arm.specialty}, ${armStatusLabel(arm.status)}, trust ${Math.round(arm.trust_score * 100)} percent`}
              onClick={() => onSelectArm(arm)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  onSelectArm(arm);
                }
              }}
              className="group"
            >
              {(isSelected || isActive) ? (
                <circle
                  cx={x}
                  cy={y}
                  r={43}
                  fill="none"
                  stroke={accent}
                  strokeWidth={2.2}
                  strokeOpacity={0.7}
                />
              ) : null}
              {/* Trust track */}
              <circle
                cx={x}
                cy={y}
                r={TRUST_R}
                fill="var(--bg-surface)"
                stroke="var(--border-strong)"
                strokeWidth={3.5}
              />
              {/* Trust arc */}
              <circle
                cx={x}
                cy={y}
                r={TRUST_R}
                fill="none"
                stroke={arm.status === 'quarantined' ? 'var(--rose)' : accent}
                strokeWidth={3.8}
                strokeLinecap="round"
                strokeDasharray={TRUST_CIRC}
                strokeDashoffset={dashOffset}
                transform={`rotate(-90 ${x.toFixed(1)} ${y.toFixed(1)})`}
              />
              <image
                href={armAvatarSrc(arm.id)}
                x={x - NODE_R}
                y={y - NODE_R}
                width={NODE_R * 2}
                height={NODE_R * 2}
                opacity={arm.status === 'quarantined' ? 0.48 : 1}
              />
              {/* Status dot */}
              <circle
                cx={x + 24}
                cy={y + 24}
                r={6.5}
                fill={statusStroke(arm.status)}
                stroke="var(--bg-surface)"
                strokeWidth={2.2}
              />
              {/* Fault-mode indicator */}
              {arm.fault_mode !== 'none' ? (
                <g transform={`translate(${x - 24} ${y - 24})`}>
                  <circle r={8} fill="var(--amber)" stroke="var(--bg-surface)" strokeWidth={2} />
                  <text textAnchor="middle" y={3.5} fontSize="10" fontWeight="800" fill="#07101E">
                    !
                  </text>
                </g>
              ) : null}
              {/* Label */}
              <text
                x={x}
                y={labelY}
                textAnchor="middle"
                fontSize="12"
                fontWeight="700"
                fill="var(--ink)"
              >
                {arm.emoji} {arm.name}
              </text>
              <text
                x={x}
                y={labelY + 13}
                textAnchor="middle"
                fontSize="10"
                fill="var(--ink-muted)"
              >
                {arm.status === 'quarantined'
                  ? 'Quarantined'
                  : `${arm.role} · ${Math.round(arm.trust_score * 100)}%`}
              </text>
            </g>
          );
        })}
      </svg>
    </div>
  );
}
