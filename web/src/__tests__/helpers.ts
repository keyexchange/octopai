import { vi } from 'vitest';
import pkgRaw from '../../package.json?raw';
import type {
  ArmSummary,
  NodeStatus,
  QuorumInfo,
  TaskRecord,
  UserProfile,
} from '../lib/types';

/** Current app version, read from package.json so tests never carry a stale literal. */
export const APP_VERSION = (JSON.parse(pkgRaw) as { version: string }).version;

export const TEST_USER: UserProfile = {
  id: 'usr-1',
  username: 'ash',
  display_name: 'Prof Ash',
  role: 'admin',
  workspace_id: 'ws_default',
  wallet_id: 'acct:operator',
  created_at: '2026-12-16T02:55:00Z',
  active: true,
};

export const TEST_STATUS: NodeStatus = {
  name: 'OctopAI',
  version: APP_VERSION,
  author: 'Prof Ash (ash@keyexchange.org)',
  node_id: 'node-alpha',
  node_did: 'did:key:z6MkoctopaiNodeAlpha1234567890',
  fabric_name: 'keyexchange-local',
  pq_algorithm: 'ML-DSA-65 (FIPS 204) + Ed25519',
  pq_public_key_fingerprint: 'blake3:abcdef0123456789abcdef0123456789',
  tls_enabled: false,
  setup_required: false,
  uptime_ms: 125_000,
  started_at: '2026-12-16T02:55:00Z',
  arms_total: 8,
  arms_healthy: 8,
  arms_quarantined: 0,
  bft_height: 0,
  bft_fault_tolerance_f: 2,
  bft_quorum_size: 6,
  tasks_total: 0,
  ledger_entries: 9,
  ledger_balanced: true,
  ledger_head_hash: 'blake3:00112233445566778899aabbccddeeff',
  memory_total: 0,
  wasm_runs_total: 0,
  products_total: 0,
  protocols: {
    mcp: '2026-07-28',
    a2a: '1.0',
    x402: '1.0',
    ap2: '1.0',
    toon: '1.0',
    graphlink: '2.0',
  },
  latency_ms: {
    p50: null,
    p95: null,
    p99: null,
    last: null,
    budget_ms: 300,
    samples: 0,
  },
};

const ARM_SPECS = [
  ['arm-coral', 'Coral', '🧠', 'reason', 'Reasoning & Planning', '#F06449', 'core', ['reason', 'plan'], 1200],
  ['arm-nori', 'Nori', '🌿', 'memory', 'Memory & Recall', '#10B981', 'edge', ['memory', 'recall'], 600],
  ['arm-vega', 'Vega', '🧭', 'route', 'Signal & Topology', '#06B6D4', 'edge', ['route', 'probe'], 400],
  ['arm-kuro', 'Kuro', '🛡️', 'guard', 'Consensus & Trust', '#6366F1', 'enclave', ['verify', 'bft'], 900],
  ['arm-saffron', 'Saffron', '⚖️', 'ledger', 'Clearing & Pricing', '#F59E0B', 'core', ['settle', 'price'], 500],
  ['arm-pearl', 'Pearl', '🫧', 'codec', 'Graphlink & TOON', '#A855F7', 'edge', ['compress', 'toon'], 350],
  ['arm-tide', 'Tide', '🌊', 'tools', 'MCP & A2A Bridge', '#0EA5E9', 'cloud', ['mcp', 'a2a'], 700],
  ['arm-ember', 'Ember', '🔥', 'sandbox', 'Wasm Edge Compute', '#F43F5E', 'enclave', ['wasm', 'compute'], 800],
] as const;

export function makeTestArms(): ArmSummary[] {
  return ARM_SPECS.map(([id, name, emoji, role, specialty, accent, tier, caps, cost], idx) => ({
    id,
    name,
    emoji,
    role,
    specialty,
    accent,
    tier,
    did: `did:key:z6Mk${name}000000000000000000${idx}`,
    public_key_hex: `${'ab'.repeat(30)}000${idx}`,
    capabilities: [...caps],
    status: 'healthy',
    trust_score: 0.95,
    base_cost_ukex: cost,
    stake_ukex: 10_000_000,
    wallet_id: `acct:${id}`,
    balance_ukex: 25_000_000,
    tasks_completed: 0,
    tasks_failed: 0,
    avg_latency_ms: null,
    last_active_at: null,
    circuit_state: 'closed',
    fault_mode: 'none',
  }));
}

export const TEST_QUORUM: QuorumInfo = {
  n: 8,
  f: 2,
  required: 6,
  healthy: 8,
  quarantined: 0,
  can_finalize: true,
};

export const TEST_TASK: TaskRecord = {
  id: 'task-1',
  workspace_id: 'ws_default',
  prompt: 'Compare tiered memory paging against monolithic context windows.',
  capability: 'reason',
  strategy: 'balanced',
  selected_arm_id: 'arm-coral',
  selected_arm_name: 'Coral',
  status: 'completed',
  execution_engine: 'local-kernel:arm-coral',
  output_text: 'Tiered paging bounds active context tokens while keeping archival recall.',
  output_toon: 'arm: Coral\nsummary: Tiered paging bounds tokens',
  latency_ms: 14.2,
  stage_timings_ms: {
    route_ms: 1.2,
    memory_ms: 2.1,
    execute_ms: 4.5,
    bft_ms: 5.0,
    settle_ms: 1.4,
  },
  cost_ukex: 1200,
  bft_height: 1,
  bft_commit_hash: 'blake3:commit1234567890abcdef',
  provenance_hash: 'blake3:prov1234567890abcdef',
  ed25519_sig: 'ed25519:sig1234567890abcdef',
  pq_sig_fingerprint: 'blake3:pq1234567890abcdef',
  compression_saved_pct: 41.5,
  created_at: '2026-12-16T03:00:00Z',
};

export function jsonResponse(
  body: unknown,
  status = 200,
  headers: Record<string, string> = {},
): Response {
  return new Response(body === null ? '' : JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json', ...headers },
  });
}

export type FetchHandler = (
  url: string,
  init: RequestInit | undefined,
) => Response | Promise<Response>;

export function installFetchStub(handler: FetchHandler) {
  const spy = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.toString() : input.url;
    if (url === '/api/v1/auth/csrf' && (!init?.method || init.method === 'GET')) {
      return jsonResponse({ csrf_token: 'a'.repeat(64) });
    }
    return handler(url, init);
  });
  vi.stubGlobal('fetch', spy);
  return spy;
}

export class FakeEventSource {
  static instances: FakeEventSource[] = [];
  url: string;
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;
  private listeners = new Map<string, Set<(ev: Event) => void>>();

  constructor(url: string) {
    this.url = url;
    FakeEventSource.instances.push(this);
  }

  addEventListener(type: string, cb: (ev: Event) => void) {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type)?.add(cb);
  }

  removeEventListener(type: string, cb: (ev: Event) => void) {
    this.listeners.get(type)?.delete(cb);
  }

  emit(type: string, data: unknown) {
    const ev = { data: typeof data === 'string' ? data : JSON.stringify(data) } as MessageEvent<string>;
    this.listeners.get(type)?.forEach((cb) => cb(ev));
  }

  close() {
    this.closed = true;
  }
}
