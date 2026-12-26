// OctopAI v2.0.0 — SSE event parser & summary formatter
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { formatKexCompact } from './format';
import type { LiveStreamItem, SseEventKind } from './types';

let seqCounter = 0;

export const SSE_EVENT_KINDS: ReadonlyArray<SseEventKind> = [
  'mesh',
  'link',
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
  const body =
    rec?.payload && typeof rec.payload === 'object'
      ? (rec.payload as Record<string, unknown>)
      : rec;
  let summary = `${kind} event received`;
  let armId: string | undefined;

  if (kind === 'task' && body) {
    const arm = String(body.selected_arm_name ?? body.arm_name ?? body.selected_arm_id ?? 'arm');
    const st = String(body.status ?? 'updated');
    summary = `Task ${st} on ${arm}`;
    if (typeof body.selected_arm_id === 'string') armId = body.selected_arm_id;
    else if (typeof body.arm_id === 'string') armId = body.arm_id;
  } else if (kind === 'bft' && body) {
    if (body.kind === 'slash') {
      const who = String(
        body.validator_name ?? body.arm_name ?? body.validator_id ?? body.arm_id ?? 'validator',
      );
      const amtRaw = body.slashed_ukex ?? body.amount_ukex;
      const amt =
        typeof amtRaw === 'number' || typeof amtRaw === 'string'
          ? formatKexCompact(amtRaw)
          : null;
      const reason = typeof body.reason === 'string' && body.reason ? ` (${body.reason})` : '';
      summary =
        amt && amt !== '—' ? `Slashed ${who} for ${amt}${reason}` : `Slashed ${who}${reason}`;
      if (typeof body.validator_id === 'string') armId = body.validator_id;
      else if (typeof body.arm_id === 'string') armId = body.arm_id;
    } else {
      const h = body.height !== undefined ? `#${String(body.height)}` : 'round';
      const topic = typeof body.topic === 'string' ? ` · ${body.topic}` : '';
      summary =
        body.committed === false
          ? `BFT ${h} refused (no quorum)`
          : `BFT block ${h} finalized${topic}`;
      if (typeof body.proposer_id === 'string') armId = body.proposer_id;
    }
  } else if (kind === 'ledger' && body) {
    if (typeof body.buyer === 'string' && typeof body.title === 'string') {
      const amtRaw = body.amount_ukex ?? body.price_ukex;
      const amt =
        typeof amtRaw === 'number' || typeof amtRaw === 'string'
          ? formatKexCompact(amtRaw)
          : null;
      summary =
        amt && amt !== '—'
          ? `${body.buyer} purchased ${body.title} (${amt})`
          : `${body.buyer} purchased ${body.title}`;
    } else {
      const from = String(body.from_account ?? body.debit_account ?? body.from ?? '');
      const to = String(body.to_account ?? body.credit_account ?? body.to ?? '');
      const memo = typeof body.memo === 'string' && body.memo ? body.memo : 'entry posted';
      summary = from && to ? `${from} → ${to} · ${memo}` : `Ledger: ${memo}`;
    }
  } else if (kind === 'mesh' && rec) {
    const key =
      typeof rec.key_expr === 'string'
        ? rec.key_expr
        : typeof body?.key_expr === 'string'
          ? body.key_expr
          : 'octopai/mesh';
    summary = `Published ${key}`;
  } else if (kind === 'link') {
    const from = typeof body?.from === 'string' ? body.from : 'Another node';
    summary = `${from} sent ${typeof rec?.key_expr === 'string' ? rec.key_expr : 'an event'}`;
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
