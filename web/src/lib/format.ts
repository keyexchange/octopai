// OctopAI v2.0.0 — Pure formatting, polarity, geometry & validation utilities
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import type {
  ArmStatus,
  OttiMood,
  Product,
  StickerName,
  UserRole,
  WasmExportSig,
} from './types';

export const UKEX_PER_KEX = 1_000_000;
export const MAX_WASM_BYTES = 256 * 1024;
export const WASM_MAGIC = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00] as const;
export const VOICE_BUDGET_MS = 300;
export const VOICE_STT_BUDGET_MS = 150;
export const VOICE_REASON_BUDGET_MS = 50;
export const VOICE_TTS_BUDGET_MS = 100;

/**
 * Exact precomputed 8-point clockwise unit-circle coordinates starting at 12 o'clock (top).
 * Uses exact constants (0, ±sqrt(2)/2, ±1) without trigonometric calls.
 */
export const OCTO_UNIT_RING: ReadonlyArray<{ dx: number; dy: number; angleDeg: number }> = [
  { dx: 0, dy: -1, angleDeg: -90 },
  { dx: 0.70710678, dy: -0.70710678, angleDeg: -45 },
  { dx: 1, dy: 0, angleDeg: 0 },
  { dx: 0.70710678, dy: 0.70710678, angleDeg: 45 },
  { dx: 0, dy: 1, angleDeg: 90 },
  { dx: -0.70710678, dy: 0.70710678, angleDeg: 135 },
  { dx: -1, dy: 0, angleDeg: 180 },
  { dx: -0.70710678, dy: -0.70710678, angleDeg: -135 },
];

/**
 * Precomputed 12-point unit-circle coordinates (for custom arms beyond 8).
 */
export const TWELVE_UNIT_RING: ReadonlyArray<{ dx: number; dy: number }> = [
  { dx: 0, dy: -1 },
  { dx: 0.5, dy: -0.8660254 },
  { dx: 0.8660254, dy: -0.5 },
  { dx: 1, dy: 0 },
  { dx: 0.8660254, dy: 0.5 },
  { dx: 0.5, dy: 0.8660254 },
  { dx: 0, dy: 1 },
  { dx: -0.5, dy: 0.8660254 },
  { dx: -0.8660254, dy: 0.5 },
  { dx: -1, dy: 0 },
  { dx: -0.8660254, dy: -0.5 },
  { dx: -0.5, dy: -0.8660254 },
];

export function ringPoint(index: number, ringSize: number): { dx: number; dy: number } {
  if (ringSize <= 8) {
    return OCTO_UNIT_RING[index % OCTO_UNIT_RING.length];
  }
  if (ringSize <= 12) {
    return TWELVE_UNIT_RING[index % TWELVE_UNIT_RING.length];
  }
  const theta = (2 * Math.PI * index) / Math.max(ringSize, 1);
  return { dx: Math.sin(theta), dy: -Math.cos(theta) };
}

const CANONICAL_ARM_IDS = new Set([
  'arm-coral',
  'arm-nori',
  'arm-vega',
  'arm-kuro',
  'arm-saffron',
  'arm-pearl',
  'arm-tide',
  'arm-ember',
]);

export function armAvatarSrc(armId: string): string {
  if (CANONICAL_ARM_IDS.has(armId)) {
    return `/brand/svg/${armId}.svg`;
  }
  return '/brand/svg/logo-mark.svg';
}

export function ottiMoodSrc(mood: OttiMood): string {
  return `/brand/svg/otti-${mood}.svg`;
}

export function stickerSrc(name: StickerName): string {
  return `/brand/svg/sticker-${name}.svg`;
}

/**
 * Format exact integer micro-KEX (1 KEX = 1,000,000 ukex) without floating-point drift.
 */
export function formatKex(ukex: number | string | null | undefined, decimals = 2): string {
  if (ukex === null || ukex === undefined || ukex === '') return '—';
  let whole: bigint;
  if (typeof ukex === 'string') {
    const trimmed = ukex.trim();
    if (!/^-?\d+$/.test(trimmed)) return '—';
    whole = BigInt(trimmed);
  } else {
    if (!Number.isFinite(ukex)) return '—';
    whole = BigInt(Math.trunc(ukex));
  }
  const negative = whole < 0n;
  const abs = negative ? -whole : whole;
  const intPart = abs / 1_000_000n;
  const fracRaw = (abs % 1_000_000n).toString().padStart(6, '0');
  const clamped = Math.max(0, Math.min(6, decimals));
  const intFormatted = intPart.toString().replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  const sign = negative ? '-' : '';
  if (clamped === 0) return `${sign}${intFormatted} KEX`;
  const frac = fracRaw.slice(0, clamped);
  return `${sign}${intFormatted}.${frac} KEX`;
}

/**
 * KEX formatter for prices, fees, and costs. Always exact: shows at least two decimals and as
 * many more (up to six) as the amount needs, so a 0.019999 KEX charge is never shown as 0.01.
 * Uses BigInt throughout so large i128 micro-KEX strings never lose precision.
 */
export function formatKexCompact(ukex: number | string | null | undefined): string {
  if (ukex === null || ukex === undefined || ukex === '') return '—';
  let whole: bigint;
  if (typeof ukex === 'string') {
    const trimmed = ukex.trim();
    if (!/^-?\d+$/.test(trimmed)) return '—';
    whole = BigInt(trimmed);
  } else {
    if (!Number.isFinite(ukex)) return '—';
    whole = BigInt(Math.trunc(ukex));
  }
  const abs = whole < 0n ? -whole : whole;
  if (abs === 0n) return '0.00 KEX';
  return formatKex(whole.toString(), 6).replace(/0{1,4} KEX$/, ' KEX');
}

/**
 * Plain English singular/plural formatter (e.g., pluralize(1, 'task') -> '1 task', pluralize(2, 'entry', 'entries') -> '2 entries').
 */
export function pluralize(count: number, singular: string, plural = `${singular}s`): string {
  return `${count} ${count === 1 ? singular : plural}`;
}

/**
 * Parse a user-entered KEX decimal string into exact integer micro-KEX.
 */
export function parseKexToUkex(input: string): number | null {
  const cleaned = input.trim();
  if (!/^\d+(?:\.\d{0,6})?$/.test(cleaned)) return null;
  const [intStr, fracStr = ''] = cleaned.split('.');
  const padded = fracStr.padEnd(6, '0');
  const parsed = Number(BigInt(intStr) * 1_000_000n + BigInt(padded));
  if (!Number.isSafeInteger(parsed) || parsed < 0) return null;
  return parsed;
}

export function formatMs(ms: number | null | undefined, emptyLabel = 'No runs yet'): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms)) return emptyLabel;
  if (ms < 1) return `${ms.toFixed(2)} ms`;
  if (ms < 100) return `${ms.toFixed(1)} ms`;
  return `${Math.round(ms)} ms`;
}

export function formatUs(us: number | null | undefined): string {
  if (us === null || us === undefined || !Number.isFinite(us)) return '—';
  if (us >= 1000) return `${(us / 1000).toFixed(2)} ms`;
  return `${Math.round(us)} µs`;
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return '—';
  const abs = Math.abs(bytes);
  if (abs < 1024) return `${Math.round(bytes)} B`;
  if (abs < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

export function formatPct(num: number | null | undefined, digits = 1): string {
  if (num === null || num === undefined || !Number.isFinite(num)) return '—';
  const fixed = num.toFixed(digits);
  // A tiny negative value rounds to "-0.0"; show it as plain zero.
  return `${Number(fixed) === 0 ? fixed.replace('-', '') : fixed}%`;
}

export function formatUptime(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms) || ms < 0) return '—';
  const totalSec = Math.floor(ms / 1000);
  const days = Math.floor(totalSec / 86400);
  const hours = Math.floor((totalSec % 86400) / 3600);
  const mins = Math.floor((totalSec % 3600) / 60);
  const secs = totalSec % 60;
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${mins}m`;
  if (mins > 0) return `${mins}m ${secs}s`;
  return `${secs}s`;
}

export function formatTime(iso: string | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString([], {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

export function shortHash(raw: string | null | undefined, head = 10, tail = 6): string {
  if (!raw) return '—';
  if (raw.length <= head + tail + 3) return raw;
  return `${raw.slice(0, head)}…${raw.slice(-tail)}`;
}

export type Tone = 'good' | 'warn' | 'bad' | 'info' | 'coral' | 'indigo' | 'neutral';

export function toneClass(tone: Tone): string {
  return `tone-${tone}`;
}

export function metricToneClass(tone: 'good' | 'warn' | 'bad' | 'neutral'): string {
  return `metric-${tone}`;
}

export function passRateTone(ratio: number | null | undefined): 'good' | 'warn' | 'bad' | 'neutral' {
  if (ratio === null || ratio === undefined || !Number.isFinite(ratio)) return 'neutral';
  if (ratio >= 0.85) return 'good';
  if (ratio >= 0.7) return 'warn';
  return 'bad';
}

export function deltaTone(delta: number | null | undefined): 'good' | 'warn' | 'bad' | 'neutral' {
  if (delta === null || delta === undefined || !Number.isFinite(delta)) return 'neutral';
  if (delta > 0) return 'good';
  if (delta < 0) return 'bad';
  return 'neutral';
}

export function latencyTone(
  ms: number | null | undefined,
  budgetMs = VOICE_BUDGET_MS,
): 'good' | 'warn' | 'bad' | 'neutral' {
  if (ms === null || ms === undefined || !Number.isFinite(ms)) return 'neutral';
  if (ms <= budgetMs * 0.7) return 'good';
  if (ms <= budgetMs) return 'warn';
  return 'bad';
}

export function armStatusTone(status: ArmStatus | string): Tone {
  switch (status) {
    case 'healthy':
      return 'good';
    case 'busy':
      return 'info';
    case 'degraded':
      return 'warn';
    case 'quarantined':
      return 'bad';
    default:
      return 'neutral';
  }
}

export function armStatusLabel(status: ArmStatus | string): string {
  switch (status) {
    case 'healthy':
      return 'Healthy';
    case 'busy':
      return 'Busy';
    case 'degraded':
      return 'Degraded';
    case 'quarantined':
      return 'Quarantined';
    default:
      return status || 'Unknown';
  }
}

const ROLE_RANK: Record<UserRole, number> = {
  viewer: 1,
  agent: 2,
  operator: 3,
  admin: 4,
};

export function hasRole(current: UserRole | undefined | null, minimum: UserRole): boolean {
  if (!current) return false;
  return (ROLE_RANK[current] ?? 0) >= ROLE_RANK[minimum];
}

export function assignableApiKeyRoles(current: UserRole): UserRole[] {
  const all: UserRole[] = ['viewer', 'agent', 'operator', 'admin'];
  return all.filter((role) => hasRole(current, role));
}

export interface PasswordStrength {
  score: 0 | 1 | 2 | 3 | 4;
  label: string;
  tone: 'bad' | 'warn' | 'good' | 'neutral';
  meetsMinLength: boolean;
  hint: string;
}

const COMMON_WEAK = new Set([
  'password1234',
  'password12345',
  'password123456',
  '123456789012',
  'qwertyuiop12',
  'letmein12345',
  'admin1234567',
  'octopai12345',
  'changeme1234',
]);

export function evaluatePassword(pw: string): PasswordStrength {
  if (pw.length === 0) {
    return {
      score: 0,
      label: 'Empty',
      tone: 'neutral',
      meetsMinLength: false,
      hint: 'Use at least 12 characters. Passphrases work nicely.',
    };
  }
  if (pw.length < 12) {
    return {
      score: 1,
      label: 'Too short',
      tone: 'bad',
      meetsMinLength: false,
      hint: `${12 - pw.length} more character${12 - pw.length === 1 ? '' : 's'} needed (12 minimum).`,
    };
  }
  if (COMMON_WEAK.has(pw.toLowerCase()) || /^(.)\1+$/.test(pw)) {
    return {
      score: 1,
      label: 'Too predictable',
      tone: 'bad',
      meetsMinLength: true,
      hint: 'Avoid common words or repeated characters.',
    };
  }
  let points = 1;
  if (pw.length >= 16) points += 1;
  if (pw.length >= 22) points += 1;
  const variety =
    (/[a-z]/.test(pw) ? 1 : 0) +
    (/[A-Z]/.test(pw) ? 1 : 0) +
    (/\d/.test(pw) ? 1 : 0) +
    (/[^A-Za-z0-9]/.test(pw) ? 1 : 0);
  if (variety >= 2) points += 1;
  if (variety >= 3) points += 1;

  if (points >= 4) {
    return {
      score: 4,
      label: 'Strong',
      tone: 'good',
      meetsMinLength: true,
      hint: 'Meets length and entropy guidelines.',
    };
  }
  if (points === 3) {
    return {
      score: 3,
      label: 'Good',
      tone: 'good',
      meetsMinLength: true,
      hint: 'Good length. Adding a few more characters makes it stronger.',
    };
  }
  return {
    score: 2,
    label: 'Fair',
    tone: 'warn',
    meetsMinLength: true,
    hint: 'Meets the 12-character minimum; consider a longer passphrase.',
  };
}

export function safeHexColor(color: string | null | undefined, fallback = '#2DD4BF'): string {
  if (!color) return fallback;
  return /^#[0-9a-fA-F]{6}$/.test(color.trim()) ? color.trim() : fallback;
}

export function safeHttpUrl(raw: string | null | undefined): string | null {
  if (!raw) return null;
  try {
    const u = new URL(raw);
    if (u.protocol === 'https:' || u.protocol === 'http:') return u.toString();
    return null;
  } catch {
    return null;
  }
}

export function isValidWasmHeader(bytes: Uint8Array): boolean {
  if (bytes.length < WASM_MAGIC.length) return false;
  for (let i = 0; i < WASM_MAGIC.length; i += 1) {
    if (bytes[i] !== WASM_MAGIC[i]) return false;
  }
  return true;
}

export function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    const slice = bytes.subarray(i, i + chunk);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

export function decodeBase64Json(b64: string): unknown | null {
  try {
    const normalized = b64.replace(/-/g, '+').replace(/_/g, '/');
    const binary = atob(normalized);
    const bytes = Uint8Array.from(binary, (c) => c.charCodeAt(0));
    const text = new TextDecoder('utf-8').decode(bytes);
    return JSON.parse(text) as unknown;
  } catch {
    return null;
  }
}

export function productPriceUkex(p: Product): number {
  return p.dynamic_price_ukex ?? p.current_price_ukex ?? p.price_ukex ?? p.base_price_ukex;
}

export function normalizeWasmExport(exp: WasmExportSig | string): {
  name: string;
  params: string[];
  results: string[];
} {
  if (typeof exp === 'string') {
    const match = /^([A-Za-z0-9_.-]+)\(([^)]*)\)(?:\s*->\s*(.+))?$/.exec(exp.trim());
    if (!match) return { name: exp, params: [], results: [] };
    const params = match[2]
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    const results = match[3] ? [match[3].trim()] : [];
    return { name: match[1], params, results };
  }
  const params =
    exp.params ??
    Array.from({ length: exp.param_count ?? 0 }, (_, idx) => `arg${idx}: i32`);
  return {
    name: exp.name,
    params,
    results: exp.results ?? [],
  };
}

export function parseNumberVector(raw: string): { vector: number[] | null; reason?: string } {
  const trimmed = raw.trim();
  if (!trimmed) return { vector: null, reason: 'Enter comma-separated numbers or a JSON array.' };
  const body = trimmed.startsWith('[') && trimmed.endsWith(']') ? trimmed.slice(1, -1) : trimmed;
  const parts = body
    .split(/[\s,]+/)
    .map((s) => s.trim())
    .filter(Boolean);
  if (parts.length === 0) return { vector: null, reason: 'Vector cannot be empty.' };
  const nums: number[] = [];
  for (const part of parts) {
    const n = Number(part);
    if (!Number.isFinite(n)) {
      return { vector: null, reason: `Invalid number "${part}".` };
    }
    nums.push(n);
  }
  return { vector: nums };
}

/**
 * Deterministic 16-bit signed mono PCM test frame (16 kHz, 20 ms = 320 samples, gentle triangle wave)
 * used strictly when the user clicks "Send PCM Test Frame" to probe the live voice WebSocket.
 */
export function buildPcmProbeFrame(sampleCount = 320, period = 36, amplitude = 6400): ArrayBuffer {
  const buffer = new ArrayBuffer(sampleCount * 2);
  const view = new DataView(buffer);
  const half = Math.max(1, Math.floor(period / 2));
  for (let i = 0; i < sampleCount; i += 1) {
    const phase = i % period;
    const tri = phase < half ? (phase / half) * 2 - 1 : 1 - ((phase - half) / half) * 2;
    view.setInt16(i * 2, Math.round(tri * amplitude), true);
  }
  return buffer;
}

export function clampPct(n: number): number {
  if (!Number.isFinite(n)) return 0;
  return Math.max(0, Math.min(100, n));
}

export async function copyToClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Clipboard blocked; return false so caller displays an honest notice.
  }
  return false;
}

export function downloadJsonFile(filename: string, payload: unknown): void {
  const safeName = filename.replace(/[^A-Za-z0-9._-]/g, '_');
  const blob = new Blob([JSON.stringify(payload, null, 2)], { type: 'application/json' });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.setAttribute('href', url);
  anchor.setAttribute('download', safeName);
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
}
