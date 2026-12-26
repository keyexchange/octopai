// OctopAI v2.0.0 — Reusable UI primitives with strict runtime polarity & honest empty states
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import {
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from 'react';
import {
  AlertTriangle,
  Box,
  Check,
  Compass,
  Copy,
  Layers,
  Minimize2,
  Network,
  Radio,
  RefreshCw,
  Scale,
  Settings,
  Shield,
} from 'lucide-react';
import {
  copyToClipboard,
  evaluatePassword,
  metricToneClass,
  ottiMoodSrc,
  stickerSrc,
  toneClass,
  type Tone,
} from '../lib/format';
import type { NavIconName } from '../lib/presets';
import type { OttiMood, StickerName } from '../lib/types';

export function NavIcon({ name, className = 'h-4 w-4' }: { name: NavIconName; className?: string }) {
  switch (name) {
    case 'network':
      return <Network className={className} aria-hidden="true" />;
    case 'compass':
      return <Compass className={className} aria-hidden="true" />;
    case 'shield':
      return <Shield className={className} aria-hidden="true" />;
    case 'minimize':
      return <Minimize2 className={className} aria-hidden="true" />;
    case 'layers':
      return <Layers className={className} aria-hidden="true" />;
    case 'box':
      return <Box className={className} aria-hidden="true" />;
    case 'scale':
      return <Scale className={className} aria-hidden="true" />;
    case 'radio':
      return <Radio className={className} aria-hidden="true" />;
    case 'settings':
      return <Settings className={className} aria-hidden="true" />;
  }
}

interface KpiCardProps {
  label: string;
  metricKey: string;
  display: string;
  detail?: string;
  tone?: 'good' | 'warn' | 'bad' | 'neutral';
  bindColor?: 'pass_rate' | 'delta' | 'lower_is_better';
  icon?: ReactNode;
}

export function KpiCard({
  label,
  metricKey,
  display,
  detail,
  tone = 'neutral',
  bindColor,
  icon,
}: KpiCardProps) {
  return (
    <div className="octo-card p-4 flex flex-col justify-between gap-2">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-semibold text-muted">{label}</span>
        {icon ? <span className="text-muted">{icon}</span> : null}
      </div>
      <div
        data-metric={metricKey}
        data-bind-color={bindColor}
        className={`font-display text-2xl font-bold tabular leading-tight ${metricToneClass(tone)}`}
      >
        {display}
      </div>
      {detail ? <p className="text-xs text-muted leading-snug">{detail}</p> : null}
    </div>
  );
}

interface StatusPillProps {
  tone?: Tone;
  children: ReactNode;
  className?: string;
}

export function StatusPill({ tone = 'neutral', children, className = '' }: StatusPillProps) {
  return <span className={`octo-pill ${toneClass(tone)} ${className}`}>{children}</span>;
}

interface EmptyStateProps {
  title: string;
  description: string;
  sticker?: StickerName;
  mood?: OttiMood;
  action?: ReactNode;
  compact?: boolean;
}

export function EmptyState({
  title,
  description,
  sticker,
  mood = 'cozy',
  action,
  compact = false,
}: EmptyStateProps) {
  const src = sticker ? stickerSrc(sticker) : ottiMoodSrc(mood);
  return (
    <div
      className={`octo-inset flex flex-col items-center justify-center text-center ${
        compact ? 'px-4 py-6' : 'px-6 py-10'
      }`}
    >
      <img
        src={src}
        alt=""
        width={compact ? 48 : 64}
        height={compact ? 48 : 64}
        className={`${compact ? 'h-12 w-12' : 'h-16 w-16'} mb-3 rounded-2xl`}
      />
      <h3 className="text-sm font-bold text-ink">{title}</h3>
      <p className="mt-1 max-w-md text-xs text-muted leading-relaxed">{description}</p>
      {action ? <div className="mt-4 flex flex-wrap justify-center gap-2">{action}</div> : null}
    </div>
  );
}

interface ErrorBannerProps {
  message: string;
  onRetry?: () => void;
  title?: string;
}

export function ErrorBanner({ message, onRetry, title = 'Request failed' }: ErrorBannerProps) {
  return (
    <div
      role="alert"
      className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[color-mix(in_srgb,var(--rose)_38%,transparent)] bg-[var(--rose-soft)] px-4 py-3 text-xs"
    >
      <div className="flex items-start gap-2.5 min-w-0">
        <AlertTriangle className="h-4 w-4 shrink-0 text-[var(--rose)] mt-0.5" />
        <div className="min-w-0">
          <span className="font-semibold text-ink">{title}: </span>
          <span className="text-secondary break-words">{message}</span>
        </div>
      </div>
      {onRetry ? (
        <button type="button" onClick={onRetry} className="octo-btn octo-btn-sm">
          <RefreshCw className="h-3.5 w-3.5" />
          Retry
        </button>
      ) : null}
    </div>
  );
}

export function LoadingBlock({ label = 'Loading live data…' }: { label?: string }) {
  return (
    <div
      role="status"
      className="octo-card flex items-center justify-center gap-3 p-8 text-sm text-muted"
    >
      <img src="/brand/svg/otti-thinking.svg" alt="" width={36} height={36} className="h-9 w-9" />
      <span>{label}</span>
    </div>
  );
}

export interface TabDef<T extends string> {
  id: T;
  label: string;
}

/** Attributes for the element that shows the content of the selected tab. */
export function tabPanelProps(idBase: string, tabId: string) {
  return {
    role: 'tabpanel',
    id: `${idBase}-panel-${tabId}`,
    'aria-labelledby': `${idBase}-tab-${tabId}`,
  } as const;
}

interface TabListProps<T extends string> {
  idBase: string;
  label: string;
  tabs: ReadonlyArray<TabDef<T>>;
  active: T;
  onChange: (id: T) => void;
  className?: string;
  tabClassName?: string;
}

/**
 * Tab list following the WAI-ARIA tabs pattern: one tab stop, Left/Right/Home/End move
 * between tabs, and each tab names the panel it controls.
 */
export function TabList<T extends string>({
  idBase,
  label,
  tabs,
  active,
  onChange,
  className = 'octo-tabs',
  tabClassName = 'octo-tab',
}: TabListProps<T>) {
  const tabRefs = useRef(new Map<string, HTMLButtonElement>());

  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const idx = tabs.findIndex((t) => t.id === active);
    let next = -1;
    if (e.key === 'ArrowRight') next = (idx + 1) % tabs.length;
    else if (e.key === 'ArrowLeft') next = (idx - 1 + tabs.length) % tabs.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = tabs.length - 1;
    if (next < 0) return;
    e.preventDefault();
    const target = tabs[next];
    onChange(target.id);
    tabRefs.current.get(target.id)?.focus();
  };

  return (
    <div className={className} role="tablist" aria-label={label} onKeyDown={onKeyDown}>
      {tabs.map((t) => {
        const selected = t.id === active;
        return (
          <button
            key={t.id}
            ref={(el) => {
              if (el) tabRefs.current.set(t.id, el);
              else tabRefs.current.delete(t.id);
            }}
            type="button"
            role="tab"
            id={`${idBase}-tab-${t.id}`}
            aria-selected={selected}
            aria-controls={`${idBase}-panel-${t.id}`}
            tabIndex={selected ? 0 : -1}
            className={tabClassName}
            onClick={() => onChange(t.id)}
          >
            {t.label}
          </button>
        );
      })}
    </div>
  );
}

export function CopyButton({
  text,
  label = 'Copy',
  className = '',
}: {
  text: string;
  label?: string;
  className?: string;
}) {
  const [state, setState] = useState<'idle' | 'copied' | 'failed'>('idle');
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    };
  }, []);

  const handleCopy = async () => {
    const ok = await copyToClipboard(text);
    setState(ok ? 'copied' : 'failed');
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => {
      timerRef.current = null;
      setState('idle');
    }, 1800);
  };

  return (
    <button
      type="button"
      onClick={handleCopy}
      className={`octo-btn octo-btn-sm ${className}`}
      aria-label={state === 'copied' ? 'Copied' : state === 'failed' ? 'Copy unavailable' : label}
    >
      {state === 'copied' ? (
        <>
          <Check className="h-3.5 w-3.5 text-[var(--kelp)]" />
          Copied
        </>
      ) : state === 'failed' ? (
        <>
          <Copy className="h-3.5 w-3.5" />
          Unavailable
        </>
      ) : (
        <>
          <Copy className="h-3.5 w-3.5" />
          {label}
        </>
      )}
    </button>
  );
}

export function PasswordMeter({ password }: { password: string }) {
  const info = evaluatePassword(password);
  const barColor =
    info.tone === 'good'
      ? 'var(--kelp)'
      : info.tone === 'warn'
        ? 'var(--amber)'
        : info.tone === 'bad'
          ? 'var(--rose)'
          : 'var(--border-strong)';

  return (
    <div className="mt-2 space-y-1.5" aria-live="polite">
      <div className="grid grid-cols-4 gap-1.5">
        {[1, 2, 3, 4].map((seg) => (
          <div
            key={seg}
            className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden"
          >
            <div
              className="h-full rounded-full transition-all duration-200"
              style={{
                width: info.score >= seg ? '100%' : '0%',
                backgroundColor: barColor,
              }}
            />
          </div>
        ))}
      </div>
      <div className="flex items-center justify-between gap-2 text-[11px]">
        <span className="text-muted">{info.hint}</span>
        {password.length > 0 ? (
          <span className={`font-semibold ${metricToneClass(info.tone)}`}>{info.label}</span>
        ) : null}
      </div>
    </div>
  );
}

export function JsonBlock({
  data,
  maxHeightClass = 'max-h-72',
}: {
  data: unknown;
  maxHeightClass?: string;
}) {
  const formatted = typeof data === 'string' ? data : JSON.stringify(data, null, 2);
  return (
    <pre
      className={`octo-inset ${maxHeightClass} overflow-auto p-3 text-xs font-mono text-secondary leading-relaxed whitespace-pre-wrap break-words`}
    >
      {formatted}
    </pre>
  );
}
