// OctopAI v2.0.0 — Strict GET/POST API client with in-memory CSRF & HttpOnly cookies
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import type {
  ApiErrorEnvelope,
  ApiKeyRecord,
  ArmBrief,
  ArmBriefResponse,
  ArmModelConfig,
  ArmsResponse,
  ArmSummary,
  AuditEntry,
  AuthMeResponse,
  AuthSessionResponse,
  BftProposeResponse,
  BftStatusResponse,
  BftVerifyResponse,
  CodecHistoryItem,
  ContextDeltaResponse,
  CsrfResponse,
  FaultMode,
  GraphlinkCompressResponse,
  GraphlinkMode,
  LedgerEntry,
  LedgerOverviewResponse,
  LedgerVerifyResponse,
  LinksStatusResponse,
  Mandate,
  McpCatalogResponse,
  McpExternalServer,
  MemoryCreateResponse,
  MemoryListResponse,
  MemorySearchResponse,
  MemoryTier,
  MeshEvent,
  MeshEventsResponse,
  ModelCallRecord,
  ModelPrice,
  NodeStatus,
  PeerNode,
  PreviewRouteResponse,
  Product,
  ProductAccessGranted,
  ProductPurchaseResponse,
  ProviderKind,
  ProviderRecord,
  ReviewerStat,
  RouteTaskRequest,
  RouteTaskResponse,
  RoutingStrategy,
  SandboxModulesResponse,
  TaskDetailResponse,
  TaskRecord,
  TasksListResponse,
  ToonDecodeResponse,
  ToonEncodeResponse,
  UserProfile,
  UserRole,
  VoiceProbeResponse,
  WasmModuleInfo,
  WasmRunRecord,
  X402Challenge,
} from './types';

export const MCP_PROTOCOL_VERSION = '2026-07-28';

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly payload: unknown;

  constructor(status: number, code: string, message: string, payload?: unknown) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
    this.payload = payload;
  }
}

// Stored strictly in JS module memory — never in localStorage or sessionStorage.
let csrfTokenMemory: string | null = null;
let csrfInflight: Promise<string> | null = null;
let csrfInflightForced = false;
let onUnauthorizedHandler: (() => void) | null = null;

const UNAUTHORIZED_EXCLUDED_PATHS = new Set([
  '/api/v1/auth/login',
  '/api/v1/auth/setup',
  '/api/v1/auth/register',
  '/api/v1/auth/password',
  '/api/v1/auth/me',
  '/api/v1/auth/csrf',
]);

function shouldTriggerUnauthorized(path: string): boolean {
  const clean = path.split('?')[0];
  return !UNAUTHORIZED_EXCLUDED_PATHS.has(clean);
}

export function setUnauthorizedHandler(handler: (() => void) | null): void {
  onUnauthorizedHandler = handler;
}

export function clearCsrfToken(): void {
  csrfTokenMemory = null;
  csrfInflight = null;
  csrfInflightForced = false;
}

export function setCsrfToken(token: string | null): void {
  csrfTokenMemory = token;
}

export function getCachedCsrfToken(): string | null {
  return csrfTokenMemory;
}

async function parseJsonSafe(res: Response): Promise<unknown> {
  const text = await res.text();
  if (!text) return null;
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return { raw: text };
  }
}

function toApiError(status: number, body: unknown, fallback: string): ApiError {
  if (body && typeof body === 'object' && 'error' in body) {
    const env = body as Partial<ApiErrorEnvelope>;
    if (env.error && typeof env.error === 'object') {
      return new ApiError(
        status,
        String(env.error.code || 'internal_error'),
        String(env.error.message || fallback),
        body,
      );
    }
  }
  return new ApiError(status, status === 401 ? 'unauthorized' : 'internal_error', fallback, body);
}

export async function ensureCsrfToken(forceRefresh = false): Promise<string> {
  if (!forceRefresh && csrfTokenMemory) return csrfTokenMemory;
  if (csrfInflight && (!forceRefresh || csrfInflightForced)) return csrfInflight;
  if (forceRefresh) {
    csrfTokenMemory = null;
  }
  const p = (async () => {
    const res = await fetch('/api/v1/auth/csrf', {
      method: 'GET',
      credentials: 'same-origin',
      headers: { Accept: 'application/json' },
      cache: 'no-store',
    });
    const body = await parseJsonSafe(res);
    if (!res.ok) {
      throw toApiError(res.status, body, 'Could not fetch CSRF token.');
    }
    const token = (body as Partial<CsrfResponse> | null)?.csrf_token;
    if (!token || typeof token !== 'string') {
      throw new ApiError(500, 'csrf_failed', 'Server returned an empty CSRF token.');
    }
    csrfTokenMemory = token;
    return token;
  })();
  csrfInflight = p;
  csrfInflightForced = forceRefresh;
  try {
    return await p;
  } finally {
    if (csrfInflight === p) {
      csrfInflight = null;
      csrfInflightForced = false;
    }
  }
}

async function requestGet<T>(path: string, extraHeaders?: Record<string, string>): Promise<T> {
  const res = await fetch(path, {
    method: 'GET',
    credentials: 'same-origin',
    headers: {
      Accept: 'application/json',
      ...extraHeaders,
    },
    cache: 'no-store',
  });
  const body = await parseJsonSafe(res);
  if (!res.ok) {
    const err = toApiError(res.status, body, `Request failed (${res.status}).`);
    if (res.status === 401 && shouldTriggerUnauthorized(path) && onUnauthorizedHandler) {
      onUnauthorizedHandler();
    }
    throw err;
  }
  return body as T;
}

async function requestPostRaw(
  path: string,
  payload: unknown,
  extraHeaders?: Record<string, string>,
  allowCsrfRetry = true,
): Promise<{ body: unknown; headers: Headers; status: number }> {
  const token = await ensureCsrfToken(false);
  const res = await fetch(path, {
    method: 'POST',
    credentials: 'same-origin',
    headers: {
      Accept: 'application/json',
      'Content-Type': 'application/json',
      'X-CSRF-Token': token,
      ...extraHeaders,
    },
    cache: 'no-store',
    body: JSON.stringify(payload ?? {}),
  });
  const body = await parseJsonSafe(res);
  if (!res.ok) {
    const err = toApiError(res.status, body, `Request failed (${res.status}).`);
    if (allowCsrfRetry && (err.code === 'csrf_failed' || (res.status === 403 && /csrf/i.test(err.message)))) {
      await ensureCsrfToken(true);
      return requestPostRaw(path, payload, extraHeaders, false);
    }
    if (res.status === 401 && shouldTriggerUnauthorized(path) && onUnauthorizedHandler) {
      onUnauthorizedHandler();
    }
    throw err;
  }
  return { body, headers: res.headers, status: res.status };
}

async function requestPost<T>(
  path: string,
  payload?: unknown,
  extraHeaders?: Record<string, string>,
): Promise<T> {
  const { body } = await requestPostRaw(path, payload ?? {}, extraHeaders);
  return body as T;
}

function unwrapList<T>(raw: unknown, keys: string[]): T[] {
  if (Array.isArray(raw)) return raw as T[];
  if (raw && typeof raw === 'object') {
    const rec = raw as Record<string, unknown>;
    for (const k of keys) {
      if (Array.isArray(rec[k])) return rec[k] as T[];
    }
  }
  return [];
}

function unwrapItem<T>(raw: unknown, key: string): T {
  if (raw && typeof raw === 'object' && key in raw) {
    const rec = raw as Record<string, unknown>;
    if (rec[key] && typeof rec[key] === 'object') return rec[key] as T;
  }
  return raw as T;
}

export type ProductAccessResult =
  | { kind: 'granted'; data: ProductAccessGranted }
  | { kind: 'payment_required'; challenge: X402Challenge; headerRaw: string | null };

export const api = {
  // Public discovery & status
  getStatus: () => requestGet<NodeStatus>('/api/v1/status'),
  getAgentCard: () => requestGet<Record<string, unknown>>('/.well-known/agent-card.json'),

  // Auth & sessions
  getCsrf: (force = false) => ensureCsrfToken(force),
  getMe: () => requestGet<AuthMeResponse>('/api/v1/auth/me'),
  async setup(input: { username: string; display_name: string; password: string }): Promise<AuthSessionResponse> {
    const res = await requestPost<AuthSessionResponse>('/api/v1/auth/setup', input);
    if (res.csrf_token) setCsrfToken(res.csrf_token);
    else await ensureCsrfToken(true);
    return res;
  },
  async login(input: { username: string; password: string }): Promise<AuthSessionResponse> {
    const res = await requestPost<AuthSessionResponse>('/api/v1/auth/login', input);
    if (res.csrf_token) setCsrfToken(res.csrf_token);
    else await ensureCsrfToken(true);
    return res;
  },
  async register(input: { username: string; display_name: string; password: string }): Promise<AuthSessionResponse> {
    const res = await requestPost<AuthSessionResponse>('/api/v1/auth/register', input);
    if (res.csrf_token) setCsrfToken(res.csrf_token);
    else await ensureCsrfToken(true);
    return res;
  },
  async logout(): Promise<void> {
    try {
      await requestPost('/api/v1/auth/logout', {});
    } finally {
      clearCsrfToken();
    }
  },
  async changePassword(input: {
    current_password: string;
    new_password: string;
  }): Promise<{ ok?: boolean; user?: UserProfile; csrf_token?: string }> {
    const res = await requestPost<{ ok?: boolean; user?: UserProfile; csrf_token?: string }>(
      '/api/v1/auth/password',
      input,
    );
    if (res.csrf_token) setCsrfToken(res.csrf_token);
    return res;
  },
  async listApiKeys(): Promise<ApiKeyRecord[]> {
    const raw = await requestGet<unknown>('/api/v1/auth/api-keys');
    return unwrapList<ApiKeyRecord>(raw, ['api_keys', 'keys', 'items']);
  },
  async createApiKey(input: { label: string; role: UserRole }): Promise<ApiKeyRecord> {
    const raw = await requestPost<unknown>('/api/v1/auth/api-keys', input);
    return unwrapItem<ApiKeyRecord>(raw, 'api_key');
  },
  revokeApiKey: (id: string) =>
    requestPost<{ ok?: boolean }>(`/api/v1/auth/api-keys/${encodeURIComponent(id)}/revoke`, {}),

  // Arms & topology
  getArms: () => requestGet<ArmsResponse>('/api/v1/arms'),
  setArmFault: (id: string, input: { fault_mode: FaultMode; rehabilitate?: boolean }) =>
    requestPost<{ arm?: ArmSummary }>(`/api/v1/arms/${encodeURIComponent(id)}/fault`, input),
  createArm: (input: {
    name: string;
    emoji: string;
    role: string;
    specialty: string;
    accent: string;
    tier: string;
    capabilities: string[];
    base_cost_ukex: number;
    endpoint_url?: string;
  }) => requestPost<{ arm?: ArmSummary }>('/api/v1/arms', input),
  getArmBrief: (id: string) =>
    requestGet<ArmBriefResponse>(`/api/v1/arms/${encodeURIComponent(id)}/brief`),
  setArmBrief: (id: string, input: { purpose: string; refuse: string; good_result: string }) =>
    requestPost<{ brief: ArmBrief }>(`/api/v1/arms/${encodeURIComponent(id)}/brief`, input),
  setArmModel: (id: string, input: { provider_id: string | null; model?: string | null }) =>
    requestPost<{ arm_id: string; model: ArmModelConfig }>(
      `/api/v1/arms/${encodeURIComponent(id)}/model`,
      input,
    ),

  // Router & tasks
  routeTask: (input: RouteTaskRequest) => requestPost<RouteTaskResponse>('/api/v1/tasks/route', input),
  submitTask: (input: RouteTaskRequest, idempotencyKey?: string) =>
    requestPost<{ task: TaskRecord }>(
      '/api/v1/tasks',
      input,
      idempotencyKey ? { 'Idempotency-Key': idempotencyKey } : undefined,
    ),
  cancelTask: (id: string) =>
    requestPost<{ task: TaskRecord }>(`/api/v1/tasks/${encodeURIComponent(id)}/cancel`, {}),
  previewRoute: (input: {
    prompt: string;
    capability?: string;
    strategy?: RoutingStrategy;
    max_budget_ukex?: number | null;
  }) => requestPost<PreviewRouteResponse>('/api/v1/tasks/preview-route', input),
  listTasks: (limit = 50) =>
    requestGet<TasksListResponse>(`/api/v1/tasks?limit=${encodeURIComponent(String(limit))}`),
  getTask: (id: string) => requestGet<TaskDetailResponse>(`/api/v1/tasks/${encodeURIComponent(id)}`),
  listModelPrices: () =>
    requestGet<{ prices: ModelPrice[]; unit: string; note: string }>('/api/v1/model-prices'),
  addModelPrice: (input: {
    model: string;
    provider_kind?: 'openai_compat' | 'anthropic' | 'gemini' | null;
    input_usd_per_mtok: number;
    output_usd_per_mtok: number;
    effective_from?: string | null;
    note?: string;
  }) => requestPost<{ price: ModelPrice }>('/api/v1/model-prices', input),
  listModelCalls: (params?: { task_id?: string; limit?: number }) => {
    const q = new URLSearchParams();
    if (params?.task_id) q.set('task_id', params.task_id);
    if (params?.limit) q.set('limit', String(params.limit));
    const qs = q.toString();
    return requestGet<{ model_calls: ModelCallRecord[] }>(`/api/v1/model-calls${qs ? `?${qs}` : ''}`);
  },
  getReviewStats: () =>
    requestGet<{
      reviewers: ReviewerStat[];
      never_rejects_threshold: number;
      always_rejects_threshold: number;
      note: string;
    }>('/api/v1/reviews/stats'),

  // BFT consensus
  getBftStatus: () => requestGet<BftStatusResponse>('/api/v1/bft/status'),
  proposeBlock: (input: {
    topic: string;
    payload: string;
    inject_faults?: Record<string, Exclude<FaultMode, 'none'>>;
  }) => requestPost<BftProposeResponse>('/api/v1/bft/propose', input),
  verifyBft: () => requestGet<BftVerifyResponse>('/api/v1/bft/verify'),

  // Codecs
  encodeToon: (data: unknown) => requestPost<ToonEncodeResponse>('/api/v1/codec/toon/encode', { data }),
  decodeToon: (toon: string) => requestPost<ToonDecodeResponse>('/api/v1/codec/toon/decode', { toon }),
  compressGraphlink: (input: {
    baseline: number[];
    current: number[];
    epsilon: number;
    mode: GraphlinkMode;
    max_keep_ratio?: number;
  }) => requestPost<GraphlinkCompressResponse>('/api/v1/codec/graphlink/compress', input),
  contextDelta: (input: {
    previous_text: string;
    current_text: string;
    epsilon?: number;
    mode?: GraphlinkMode;
  }) => requestPost<ContextDeltaResponse>('/api/v1/codec/graphlink/context-delta', input),
  async getCodecHistory(): Promise<CodecHistoryItem[]> {
    const raw = await requestGet<unknown>('/api/v1/codec/history');
    return unwrapList<CodecHistoryItem>(raw, ['history', 'runs', 'items']);
  },

  // 3-Tier Memory
  listMemory: () => requestGet<MemoryListResponse>('/api/v1/memory'),
  createMemory: (input: {
    title: string;
    content: string;
    tier?: MemoryTier;
    tags?: string[];
    salience?: number;
  }) => requestPost<MemoryCreateResponse>('/api/v1/memory', input),
  searchMemory: (input: {
    query: string;
    top_k?: number;
    tiers?: MemoryTier[];
    use_binary_prefilter?: boolean;
  }) => requestPost<MemorySearchResponse>('/api/v1/memory/search', input),
  pageMemory: (id: string, target_tier: MemoryTier) =>
    requestPost<{ ok: boolean; id: string; tier: string; raw_bytes: number; stored_bytes: number }>(
      `/api/v1/memory/${encodeURIComponent(id)}/page`,
      { target_tier },
    ),
  deleteMemory: (id: string) =>
    requestPost<{ ok?: boolean }>(`/api/v1/memory/${encodeURIComponent(id)}/delete`, {}),

  // Wasm Sandbox
  getSandboxModules: () => requestGet<SandboxModulesResponse>('/api/v1/sandbox/modules'),
  executeSandbox: (input: {
    module_id: string;
    function: string;
    args: number[];
    fuel_limit: number;
    max_memory_pages: number;
  }) => requestPost<{ run: WasmRunRecord }>('/api/v1/sandbox/execute', input),
  async uploadSandbox(input: {
    name: string;
    description: string;
    wasm_b64: string;
  }): Promise<WasmModuleInfo> {
    const raw = await requestPost<unknown>('/api/v1/sandbox/upload', input);
    return unwrapItem<WasmModuleInfo>(raw, 'module');
  },

  // Ledger, AP2, x402 & Marketplace
  getLedgerOverview: () => requestGet<LedgerOverviewResponse>('/api/v1/ledger/overview'),
  transfer: (input: {
    from_account: string;
    to_account: string;
    amount_ukex: number;
    memo: string;
    mandate_id?: string;
  }) => requestPost<{ entry: LedgerEntry }>('/api/v1/ledger/transfer', input),
  verifyLedger: () => requestGet<LedgerVerifyResponse>('/api/v1/ledger/verify'),
  getLedgerAnchor: () => requestGet<Record<string, unknown>>('/api/v1/ledger/anchor'),
  createMandate: (input: {
    label: string;
    account_id: string;
    max_total_ukex: number;
    max_per_tx_ukex: number;
    allowed_categories: string[];
    ttl_seconds: number;
  }) => requestPost<{ mandate: Mandate }>('/api/v1/ledger/mandates', input),
  revokeMandate: (id: string) =>
    requestPost<{ ok?: boolean }>(`/api/v1/ledger/mandates/${encodeURIComponent(id)}/revoke`, {}),
  listProducts: () => requestGet<{ products: Product[] }>('/api/v1/marketplace/products'),
  publishProduct: (input: {
    title: string;
    summary: string;
    category: string;
    producer_arm_id: string;
    content: string;
    base_price_ukex: number;
    compute_tokens: number;
    parent_product_ids?: string[];
  }) => requestPost<{ product: Product }>('/api/v1/marketplace/products', input),
  async accessProduct(id: string, paymentToken?: string): Promise<ProductAccessResult> {
    const headers: Record<string, string> = { Accept: 'application/json' };
    if (paymentToken) {
      headers['PAYMENT-SIGNATURE'] = paymentToken;
      headers['X-Payment'] = paymentToken;
    }
    const res = await fetch(`/api/v1/marketplace/products/${encodeURIComponent(id)}/access`, {
      method: 'GET',
      credentials: 'same-origin',
      headers,
      cache: 'no-store',
    });
    const body = await parseJsonSafe(res);
    if (res.status === 402) {
      return {
        kind: 'payment_required',
        challenge: body as X402Challenge,
        headerRaw: res.headers.get('PAYMENT-REQUIRED'),
      };
    }
    if (!res.ok) {
      const err = toApiError(res.status, body, `Access request failed (${res.status}).`);
      if (res.status === 401 && onUnauthorizedHandler) {
        onUnauthorizedHandler();
      }
      throw err;
    }
    return { kind: 'granted', data: body as ProductAccessGranted };
  },
  purchaseProduct: (
    id: string,
    input: { buyer_account_id: string; mandate_id?: string; x402_nonce: string },
  ) =>
    requestPost<ProductPurchaseResponse>(
      `/api/v1/marketplace/products/${encodeURIComponent(id)}/purchase`,
      input,
    ),

  // Mesh, MCP, A2A, Peers, Providers, Voice, Direct Links
  getLinks: () => requestGet<LinksStatusResponse>('/api/v1/links'),
  getMeshEvents: (keyExpr = 'octopai/**', limit = 50) =>
    requestGet<MeshEventsResponse>(
      `/api/v1/mesh/events?limit=${encodeURIComponent(String(limit))}&key_expr=${encodeURIComponent(keyExpr)}`,
    ),
  publishMesh: (input: { key_expr: string; payload: unknown }) =>
    requestPost<{ event?: MeshEvent }>('/api/v1/mesh/publish', input),
  getMcpCatalog: () => requestGet<McpCatalogResponse>('/api/v1/mcp/catalog'),
  registerMcpServer: (input: { name: string; url: string }) =>
    requestPost<{ server?: McpExternalServer }>('/api/v1/mcp/servers', input),
  async callMcp(
    method: string,
    params: Record<string, unknown> | undefined,
    threadId?: string,
  ): Promise<{ result: unknown; echoedThreadId: string | null; protocolVersion: string | null }> {
    const extra: Record<string, string> = {
      'MCP-Protocol-Version': MCP_PROTOCOL_VERSION,
    };
    if (threadId && threadId.trim()) {
      extra['MCP-Thread-Id'] = threadId.trim();
    }
    const { body, headers } = await requestPostRaw(
      '/mcp',
      {
        jsonrpc: '2.0',
        id: `mcp-${Date.now()}`,
        method,
        ...(params !== undefined ? { params } : {}),
      },
      extra,
    );
    return {
      result: body,
      echoedThreadId: headers.get('MCP-Thread-Id'),
      protocolVersion: headers.get('MCP-Protocol-Version'),
    };
  },
  callA2a: (method: string, params: Record<string, unknown>) =>
    requestPost<unknown>('/a2a', {
      jsonrpc: '2.0',
      id: `a2a-${Date.now()}`,
      method,
      params,
    }),
  async listPeers(): Promise<PeerNode[]> {
    const raw = await requestGet<unknown>('/api/v1/peers');
    return unwrapList<PeerNode>(raw, ['peers', 'items']);
  },
  addPeer: (input: { name: string; url: string }) =>
    requestPost<{ peer?: PeerNode }>('/api/v1/peers', input),
  probePeer: (id: string) =>
    requestPost<Record<string, unknown>>(`/api/v1/peers/${encodeURIComponent(id)}/probe`, {}),
  async listProviders(): Promise<ProviderRecord[]> {
    const raw = await requestGet<unknown>('/api/v1/providers');
    return unwrapList<ProviderRecord>(raw, ['providers', 'items']);
  },
  addProvider: (input: {
    name: string;
    kind: ProviderKind;
    base_url: string;
    model?: string;
    api_key?: string;
  }) => requestPost<{ provider?: ProviderRecord }>('/api/v1/providers', input),
  deleteProvider: (id: string) =>
    requestPost<{ ok?: boolean }>(`/api/v1/providers/${encodeURIComponent(id)}/delete`, {}),
  probeVoice: (input: { transcript: string; stt_ms?: number; tts_ms?: number }) =>
    requestPost<VoiceProbeResponse>('/api/v1/voice/probe', input),

  // Admin: Users & Audit
  async listUsers(): Promise<UserProfile[]> {
    const raw = await requestGet<unknown>('/api/v1/admin/users');
    return unwrapList<UserProfile>(raw, ['users', 'items']);
  },
  createUser: (input: {
    username: string;
    display_name: string;
    password: string;
    role: UserRole;
  }) => requestPost<{ user?: UserProfile }>('/api/v1/admin/users', input),
  deactivateUser: (id: string) =>
    requestPost<{ ok?: boolean }>(`/api/v1/admin/users/${encodeURIComponent(id)}/deactivate`, {}),
  async getAudit(): Promise<AuditEntry[]> {
    const raw = await requestGet<unknown>('/api/v1/audit');
    return unwrapList<AuditEntry>(raw, ['entries', 'events', 'logs', 'items']);
  },
};

export function buildVoiceWsUrl(): string {
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${proto}//${window.location.host}/api/v1/voice/ws`;
}

export function errorMessage(err: unknown, fallback = 'Something went wrong. Please try again.'): string {
  if (err instanceof ApiError) return err.message;
  if (err instanceof Error && err.message) return err.message;
  return fallback;
}
