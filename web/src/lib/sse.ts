// OctopAI v1.0.0 — SSE event parser & summary formatter
// Author: Prof Ash (ash@keyexchange.com) — Apache-2.0

import type { LiveStreamItem, SseEventKind } from './types';

let seqCounter = 0;

export const SSE_EVENT_KINDS: ReadonlyArray<SseEventKind> = [
  'mesh',
  'task',
  'bft',
  'ledger',
  'heartbeat',
];

export function parseSseEvent(kind: SseEventKind, rawData: string): LiveStreamItem {
  seqCounter += 1;
  let parsed: unknown = rawData;
  try {
    parsed = JSON.parse(rawData) as unknown;
  } catch {
    parsed = rawData;
  }
  const rec = parsed && typeof parsed === 'object' ? (parsed as Record<string, unknown>) : null;
  let summary = `${kind} event received`;
  let armId: string | undefined;

  if (kind === 'task' && rec) {
    const arm = String(rec.selected_arm_name ?? rec.arm_name ?? rec.selected_arm_id ?? 'arm');
    const st = String(rec.status ?? 'updated');
    summary = `Task ${st} on ${arm}`;
    if (typeof rec.selected_arm_id === 'string') armId = rec.selected_arm_id;
    else if (typeof rec.arm_id === 'string') armId = rec.arm_id;
  } else if (kind === 'bft' && rec) {
    const h = rec.height !== undefined ? `#${String(rec.height)}` : 'round';
    const topic = typeof rec.topic === 'string' ? ` · ${rec.topic}` : '';
    summary = rec.committed === false ? `BFT ${h} refused (no quorum)` : `BFT block ${h} finalized${topic}`;
    if (typeof rec.proposer_id === 'string') armId = rec.proposer_id;
  } else if (kind === 'ledger' && rec) {
    const from = String(rec.from_account ?? rec.debit_account ?? '');
    const to = String(rec.to_account ?? rec.credit_account ?? '');
    const memo = typeof rec.memo === 'string' && rec.memo ? rec.memo : 'entry posted';
    summary = from && to ? `${from} → ${to} · ${memo}` : `Ledger: ${memo}`;
  } else if (kind === 'mesh' && rec) {
    const key = typeof rec.key_expr === 'string' ? rec.key_expr : 'octopai/mesh';
    summary = `Published ${key}`;
  } else if (kind === 'heartbeat') {
    summary = 'Node heartbeat';
  }

  return {
    uid: `sse-${Date.now()}-${seqCounter}`,
    kind,
    summary,
    armId,
    receivedAt: new Date().toISOString(),
    payload: parsed,
  };
}
