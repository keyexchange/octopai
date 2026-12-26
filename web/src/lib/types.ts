// OctopAI v2.0.0 — Canonical API & Domain Types
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

export type UserRole = 'admin' | 'operator' | 'agent' | 'viewer';

export type ApiErrorCode =
  | 'invalid_input'
  | 'unauthorized'
  | 'forbidden'
  | 'csrf_failed'
  | 'not_found'
  | 'conflict'
  | 'rate_limited'
  | 'payment_required'
  | 'mandate_exceeded'
  | 'spend_limit_reached'
  | 'task_cancelled'
  | 'task_interrupted'
  | 'sandbox_trap'
  | 'quorum_failed'
  | 'upstream_error'
  | 'internal_error';

export interface ApiErrorEnvelope {
  error: {
    code: ApiErrorCode | string;
    message: string;
  };
}

export interface LatencySummary {
  p50: number | null;
  p95: number | null;
  p99: number | null;
  last: number | null;
  budget_ms: number;
  samples: number;
}

export interface ProtocolVersions {
  mcp: string;
  a2a: string;
  x402: string;
  ap2: string;
  toon: string;
  graphlink: string;
}

export interface NodeStatus {
  name: string;
  version: string;
  author: string;
  node_id: string;
  node_did: string;
  fabric_name: string;
  pq_algorithm: string;
  pq_public_key_fingerprint: string;
  tls_enabled: boolean;
  setup_required: boolean;
  allow_public_registration?: boolean;
  uptime_ms: number;
  started_at: string;
  arms_total: number;
  arms_healthy: number;
  arms_quarantined: number;
  bft_height: number;
  bft_fault_tolerance_f: number;
  bft_quorum_size: number;
  tasks_total: number;
  ledger_entries: number;
  ledger_balanced: boolean;
  ledger_head_hash: string;
  memory_total: number;
  wasm_runs_total: number;
  products_total: number;
  protocols: ProtocolVersions;
  latency_ms: LatencySummary;
}

export interface UserProfile {
  id: string;
  username: string;
  display_name: string;
  role: UserRole;
  workspace_id: string;
  wallet_id: string;
  created_at: string;
  active?: boolean;
  is_active?: boolean;
  deactivated_at?: string | null;
}

export interface AuthMeResponse {
  authenticated: boolean;
  setup_required: boolean;
  user: UserProfile | null;
}

export interface AuthSessionResponse {
  user: UserProfile;
  csrf_token?: string;
}

export interface CsrfResponse {
  csrf_token: string;
}

export interface ApiKeyRecord {
  id: string;
  label: string;
  role: UserRole;
  prefix: string;
  key?: string;
  created_at: string;
  revoked?: boolean;
  revoked_at?: string | null;
  last_used_at?: string | null;
}

export type ArmStatus = 'healthy' | 'busy' | 'degraded' | 'quarantined';
export type CircuitState = 'closed' | 'open' | 'half_open';
export type FaultMode = 'none' | 'equivocate' | 'silent' | 'corrupt';
export type ArmTier = 'core' | 'edge' | 'enclave' | 'cloud' | string;

export interface ArmSummary {
  id: string;
  name: string;
  emoji: string;
  role: string;
  specialty: string;
  accent: string;
  tier: ArmTier;
  did: string;
  public_key_hex: string;
  capabilities: string[];
  status: ArmStatus;
  trust_score: number;
  base_cost_ukex: number;
  stake_ukex: number;
  wallet_id: string;
  balance_ukex: number;
  tasks_completed: number;
  tasks_failed: number;
  avg_latency_ms: number | null;
  last_active_at: string | null;
  circuit_state: CircuitState;
  fault_mode: FaultMode;
  endpoint_url?: string | null;
}

export interface QuorumInfo {
  n: number;
  f: number;
  required: number;
  healthy: number;
  quarantined: number;
  can_finalize: boolean;
}

export interface ArmsResponse {
  arms: ArmSummary[];
  quorum: QuorumInfo;
}

export type RoutingStrategy =
  | 'balanced'
  | 'lowest_latency'
  | 'lowest_cost'
  | 'highest_trust'
  | 'privacy_first';

export interface StageTimings {
  route_ms: number;
  memory_ms: number;
  execute_ms: number;
  review_ms?: number;
  bft_ms: number;
  settle_ms: number;
}

export type TaskStatus =
  | 'running'
  | 'completed'
  | 'failed'
  | 'rejected'
  | 'truncated'
  | 'quorum_failed'
  | 'cancelled'
  | 'interrupted';

export type ReviewStatus = 'not_requested' | 'not_reviewed' | 'approved' | 'rejected' | 'inconclusive';

export interface TaskReview {
  id: string;
  reviewer_arm_id: string;
  reviewer_arm_name: string;
  job: 'answers_question' | 'fact_check' | 'policy_check' | string;
  verdict: 'approve' | 'reject' | 'abstain';
  reason: string;
  model: string;
  provider_kind: string;
  same_model_as_executor: boolean;
  brief_version: number | null;
  model_call_id: string;
  review_hash: string;
  signature_hex: string;
  reviewer_public_key_hex: string;
}

export interface TaskReviewSummary {
  requested: boolean;
  status: ReviewStatus;
  reason?: string;
  policy?: string;
  reviews?: TaskReview[];
  digest?: string;
  warning?: string | null;
}

/** Real model usage and cost; totals are null unless every call reported them. */
export interface TaskUsage {
  model_calls: number;
  input_tokens: number | null;
  output_tokens: number | null;
  real_cost_usd_micros: number | null;
  known_cost_usd_micros?: number;
  cost_status: 'known' | 'partial' | 'unknown' | 'no_external_calls';
}

export interface TaskIntegrity {
  signed: boolean;
  reviewed: boolean;
  bft_committed: boolean | null;
  bft_payload_includes_reviews: boolean;
  meaning?: string;
}

export interface ArmBrief {
  id: string;
  arm_id: string;
  version: number;
  purpose: string;
  refuse: string;
  good_result: string;
  brief_hash: string;
  created_by: string;
  created_at: string;
}

export interface ArmModelConfig {
  default_provider_id: string | null;
  default_model: string | null;
}

export interface ArmBriefResponse {
  arm_id: string;
  current: ArmBrief | null;
  history: ArmBrief[];
  model: ArmModelConfig;
}

export interface ModelPrice {
  id: string;
  model: string;
  provider_kind: string | null;
  input_usd_micros_per_mtok: number;
  output_usd_micros_per_mtok: number;
  effective_from: string;
  note: string;
  created_by: string;
  created_at: string;
}

export interface ModelCallRecord {
  id: string;
  task_id: string;
  purpose: 'execute' | 'review' | string;
  arm_id: string;
  provider_id: string | null;
  provider_name: string;
  provider_kind: string;
  model: string;
  reported_model: string | null;
  status: 'started' | 'completed' | 'failed' | 'interrupted';
  input_tokens: number | null;
  output_tokens: number | null;
  price_id: string | null;
  cost_usd_micros: number | null;
  error: string | null;
  latency_ms: number | null;
  started_at: string;
  completed_at: string | null;
}

export interface ReviewerStat {
  reviewer_arm_id: string;
  reviewer_arm_name: string;
  reviews: number;
  approve: number;
  reject: number;
  abstain: number;
  reject_rate: number | null;
  same_model_as_executor: number;
  never_rejects: boolean;
  always_rejects: boolean;
}

export interface CandidateScore {
  arm_id: string;
  arm_name: string;
  total_score: number;
  trust_component: number;
  latency_component: number;
  cost_component: number;
  capability_component: number;
  locality_component: number;
  eligible: boolean;
  exclusion_reason: string | null;
}

export interface TaskRecord {
  id: string;
  workspace_id: string;
  prompt: string;
  capability: string;
  strategy: RoutingStrategy;
  selected_arm_id: string;
  selected_arm_name: string;
  status: TaskStatus;
  execution_engine: string;
  output_text: string;
  output_toon: string;
  latency_ms: number;
  stage_timings_ms: StageTimings;
  cost_ukex: number;
  bft_height: number | null;
  bft_commit_hash: string | null;
  provenance_hash: string;
  ed25519_sig: string;
  pq_sig_fingerprint: string;
  compression_saved_pct: number | null;
  created_at: string;
  error?: string;
  held_ukex?: number;
  model?: { source: 'request' | 'arm_default' | 'local_kernel'; provider_id?: string | null; provider_name?: string; provider_kind?: string; model?: string };
  arm_brief?: { version: number; hash: string } | null;
  grounding?: Record<string, unknown>;
  usage?: TaskUsage;
  review?: TaskReviewSummary;
  integrity?: TaskIntegrity;
}

export interface CompressionStats {
  json_bytes?: number;
  toon_bytes?: number;
  bytes_saved_pct?: number;
  tokens_saved_pct?: number;
  saved_pct?: number;
  raw_bytes?: number;
  compressed_bytes?: number;
  [key: string]: unknown;
}

export interface RouteTaskRequest {
  prompt: string;
  capability?: string;
  strategy: RoutingStrategy;
  require_bft: boolean;
  compress_payload: boolean;
  max_budget_ukex: number;
  mandate_id: string | null;
  preferred_provider_id: string | null;
  context_json: unknown | null;
  review?: boolean;
  reviewers?: number;
}

export interface RouteTaskResponse {
  task: TaskRecord;
  candidates: CandidateScore[];
  bft_round: BftRound | null;
  compression: CompressionStats | null;
  settlement: LedgerEntry | null;
}

export interface PreviewRouteResponse {
  inferred_capability: string;
  candidates: CandidateScore[];
}

export interface TasksListResponse {
  tasks: TaskRecord[];
  total: number;
}

export interface TaskDetailResponse {
  task: TaskRecord;
  candidates: CandidateScore[];
  bft_round: BftRound | null;
}

// BFT Consensus
export interface BftVote {
  validator_id?: string;
  validator_name?: string;
  arm_id?: string;
  pubkey_hex?: string;
  height?: number;
  view?: number;
  phase?: string;
  block_hash?: string | null;
  valid?: boolean;
  signature?: string;
  signature_hex?: string;
  outcome?: string;
  status?: string;
  reason?: string | null;
}

export interface BftRound {
  height?: number;
  round?: number;
  view?: number;
  proposer_id?: string;
  leader_id?: string;
  phase?: string;
  committed?: boolean;
  quorum_required?: number;
  prevotes_valid?: number;
  precommits_valid?: number;
  prevote_count?: number;
  precommit_count?: number;
  view_changes?: number | string[];
  elapsed_ms?: number;
  failure_reason?: string | null;
  reason?: string | null;
  votes?: BftVote[];
  prevotes?: BftVote[];
  precommits?: BftVote[];
  [key: string]: unknown;
}

export interface BftBlock {
  height: number;
  view?: number;
  hash?: string;
  block_hash?: string;
  prev_hash?: string;
  parent_hash?: string;
  topic?: string;
  payload_hash?: string;
  payload_preview?: string;
  payload?: string;
  proposer_id?: string;
  proposer?: string;
  round?: number;
  votes_count?: number;
  commit_signatures?: unknown[];
  signatures?: unknown[];
  quorum_cert?: unknown;
  pq_signature_fingerprint?: string;
  pq_sig_fingerprint?: string;
  ml_dsa_sig?: string;
  created_at?: string;
  timestamp?: string;
  [key: string]: unknown;
}

export interface SlashEvent {
  id?: string;
  arm_id?: string;
  validator_id?: string;
  arm_name?: string;
  validator_name?: string;
  height?: number;
  round?: number;
  view?: number;
  reason?: string;
  offense?: string;
  fault_type?: string;
  slashed_ukex?: number;
  amount_ukex?: number;
  evidence_hash?: string;
  evidence_hash_a?: string;
  evidence_hash_b?: string;
  hash_a?: string;
  hash_b?: string;
  created_at?: string;
  [key: string]: unknown;
}

export interface BftValidator {
  id?: string;
  arm_id?: string;
  name?: string;
  did?: string;
  status?: ArmStatus | string;
  stake_ukex?: number;
  trust_score?: number;
  fault_mode?: FaultMode;
  voting_power?: number;
  [key: string]: unknown;
}

export interface BftStatusResponse {
  height: number;
  head_hash: string;
  protocol: string;
  validators: BftValidator[];
  quorum: QuorumInfo;
  recent_blocks: BftBlock[];
  slashing_evidence: SlashEvent[];
}

export interface BftProposeResponse {
  committed: boolean;
  block: BftBlock | null;
  round: BftRound;
  new_slashes: SlashEvent[];
}

export interface BftVerifyResponse {
  valid: boolean;
  blocks_checked: number;
  signatures_verified: number;
  head_hash: string;
  issues: string[];
}

// Codecs
export type GraphlinkMode = 'f32' | 'i8' | 'bit1';

export interface ToonEncodeResponse {
  toon: string;
  json_bytes: number;
  toon_bytes: number;
  bytes_saved_pct: number;
  json_est_tokens: number;
  toon_est_tokens: number;
  tokens_saved_pct: number;
  roundtrip_lossless: boolean;
  elapsed_us: number;
}

export interface ToonDecodeResponse {
  data: unknown;
  elapsed_us: number;
}

export interface GraphlinkCompressResponse {
  packet_b64: string;
  raw_bytes: number;
  compressed_bytes: number;
  saved_pct: number;
  compression_ratio: number;
  dimensions: number;
  kept_dims: number;
  pruned_dims: number;
  sparsity_pct: number;
  cosine_similarity: number;
  rmse: number;
  max_abs_error: number;
  blake3: string;
  mode: GraphlinkMode | string;
  encode_us: number;
  decode_us: number;
}

export interface ContextDeltaResponse {
  vector_stats: GraphlinkCompressResponse;
  text_raw_bytes: number;
  text_delta_bytes: number;
  text_saved_pct: number;
  added_segments: string[];
  removed_count: number;
  unchanged_count: number;
  semantic_drift: number;
}

export interface CodecHistoryItem {
  id?: string;
  codec?: string;
  kind?: string;
  mode?: string;
  raw_bytes?: number;
  compressed_bytes?: number;
  saved_pct?: number;
  bytes_saved_pct?: number;
  elapsed_us?: number;
  created_at?: string;
  [key: string]: unknown;
}

// Memory
export type MemoryTier = 'working' | 'semantic' | 'archival';

export interface MemoryItem {
  id: string;
  workspace_id?: string;
  title: string;
  content: string;
  tier: MemoryTier;
  tags: string[];
  salience: number;
  token_count?: number;
  est_tokens?: number;
  tokens?: number;
  raw_bytes?: number;
  stored_bytes?: number;
  compressed_bytes?: number;
  saved_bytes?: number;
  access_count?: number;
  created_at: string;
  updated_at?: string;
}

export interface MemoryStats {
  working_count: number;
  working_tokens: number;
  working_budget_tokens: number;
  semantic_count: number;
  archival_count: number;
  total_count: number;
  archival_saved_bytes: number;
  qdrant_bridge: 'not_configured' | 'configured' | string;
}

export interface MemoryListResponse {
  items: MemoryItem[];
  stats: MemoryStats;
}

export interface MemoryCreateResponse {
  item: MemoryItem;
  evicted_to_semantic: string[];
}

export interface MemorySearchHit {
  item: MemoryItem;
  score: number;
  cosine: number;
  lexical: number;
  hamming_similarity: number;
}

export interface MemorySearchResponse {
  results: MemorySearchHit[];
  elapsed_us: number;
  candidates_scanned: number;
}

// Wasm Sandbox
export interface WasmExportSig {
  name: string;
  params?: string[];
  results?: string[];
  param_count?: number;
  signature?: string;
}

export interface WasmModuleInfo {
  id: string;
  name: string;
  description: string;
  builtin?: boolean;
  is_builtin?: boolean;
  size_bytes?: number;
  blake3?: string;
  digest?: string;
  sha256?: string;
  exports: Array<WasmExportSig | string>;
  created_at?: string;
}

export interface WasmRunRecord {
  id: string;
  module_id: string;
  function: string;
  args: number[];
  status: 'ok' | 'out_of_fuel' | 'trapped' | 'rejected';
  result: number[] | null;
  error_message: string | null;
  fuel_limit: number;
  fuel_consumed: number;
  memory_pages_limit: number;
  elapsed_us: number;
  created_at: string;
}

export interface SandboxModulesResponse {
  modules: WasmModuleInfo[];
  recent_runs: WasmRunRecord[];
}

// Ledger, AP2, x402 & Marketplace
export interface LedgerAccount {
  id: string;
  name?: string;
  label?: string;
  kind?: string;
  account_type?: string;
  owner_id?: string;
  balance_ukex: number;
  balance_kex?: string;
  locked_ukex?: number;
  created_at?: string;
}

export interface LedgerEntry {
  id: string;
  seq?: number;
  from_account?: string;
  to_account?: string;
  debit_account?: string;
  credit_account?: string;
  amount_ukex: number;
  amount_kex?: string;
  kind?: string;
  entry_type?: string;
  category?: string;
  memo?: string;
  reference_id?: string | null;
  prev_hash?: string;
  entry_hash?: string;
  hash?: string;
  signature?: string;
  ed25519_sig?: string;
  created_at: string;
}

export interface Mandate {
  id: string;
  label: string;
  account_id: string;
  max_total_ukex: number;
  max_per_tx_ukex: number;
  spent_ukex: number;
  allowed_categories: string[];
  status?: 'active' | 'revoked' | 'expired' | string;
  revoked?: boolean;
  expires_at?: string;
  signature?: string;
  created_at: string;
}

export interface Escrow {
  id: string;
  from_account?: string;
  to_account?: string;
  payer_account?: string;
  payee_account?: string;
  amount_ukex: number;
  status: string;
  memo?: string;
  task_id?: string | null;
  created_at: string;
}

export interface LedgerInvariant {
  balanced: boolean;
  total_debits_ukex: string | number;
  total_credits_ukex: string | number;
  net_account_sum_ukex?: string;
  entries_count: number;
  head_hash: string;
  chain_valid: boolean;
  signatures_verified?: number;
  issues?: string[];
}

export interface LedgerOverviewResponse {
  accounts: LedgerAccount[];
  entries: LedgerEntry[];
  mandates: Mandate[];
  invariant: LedgerInvariant;
  escrows: Escrow[];
}

export interface LedgerVerifyResponse {
  valid?: boolean;
  balanced?: boolean;
  chain_valid?: boolean;
  entries_checked?: number;
  entries_count?: number;
  signatures_verified?: number;
  legacy_hash_entries?: number;
  total_debits_ukex?: string | number;
  total_credits_ukex?: string | number;
  head_hash?: string;
  issues?: string[];
  [key: string]: unknown;
}

export interface Product {
  id: string;
  title: string;
  summary: string;
  category: string;
  producer_arm_id: string;
  producer_account_id?: string;
  base_price_ukex: number;
  current_price_ukex?: number;
  dynamic_price_ukex?: number;
  price_ukex?: number;
  compute_tokens: number;
  purchases_count?: number;
  sales_count?: number;
  content_hash?: string;
  blake3?: string;
  ed25519_sig?: string;
  pq_sig_fingerprint?: string;
  parent_product_ids?: string[];
  owned?: boolean;
  purchased?: boolean;
  created_at: string;
}

export interface X402Accept {
  scheme: string;
  network: string;
  max_amount_required_ukex: number;
  pay_to: string;
  resource: string;
  nonce: string;
  expires_at: string;
}

export interface X402Challenge {
  x402_version: number;
  error: { code: string; message: string };
  accepts: X402Accept[];
}

export interface PurchaseReceipt {
  id?: string;
  product_id?: string;
  buyer_account_id?: string;
  amount_ukex?: number;
  amount_kex?: string;
  producer_net_ukex?: number;
  royalty_ukex?: number;
  royalties?: Array<{
    parent_id?: string;
    product_id?: string;
    account_id?: string;
    amount_ukex?: number;
    entry_id?: string;
  }>;
  entry_id?: string;
  entry_hash?: string;
  signature?: string;
  created_at?: string;
  [key: string]: unknown;
}

export interface ProductAccessGranted {
  product: Product;
  content: string;
  receipt: PurchaseReceipt | null;
}

export interface ProductPurchaseResponse {
  receipt: PurchaseReceipt;
  payment_token: string;
  content: string;
  entry: LedgerEntry;
}

// Mesh, MCP, A2A, Peers, Providers, Voice, Audit
export interface MeshEvent {
  id: string;
  key_expr: string;
  payload: unknown;
  source?: string;
  publisher?: string;
  created_at: string;
}

export interface MeshEventsResponse {
  events: MeshEvent[];
  topics: Array<{ key_expr: string; count: number }>;
}

export interface McpToolDef {
  name: string;
  description?: string;
  inputSchema?: Record<string, unknown>;
  input_schema?: Record<string, unknown>;
}

export interface McpResourceDef {
  uri: string;
  name?: string;
  description?: string;
  mimeType?: string;
}

export interface McpPromptDef {
  name: string;
  description?: string;
  arguments?: Array<{ name: string; description?: string; required?: boolean }>;
}

export interface McpExternalServer {
  id: string;
  name: string;
  url: string;
  status?: string;
  created_at?: string;
}

export interface McpCatalogResponse {
  protocol_version?: string;
  tools: McpToolDef[];
  resources: McpResourceDef[];
  prompts: McpPromptDef[];
  servers?: McpExternalServer[];
  external_servers?: McpExternalServer[];
}

export interface PeerNode {
  id: string;
  name: string;
  url: string;
  node_id?: string | null;
  node_did?: string | null;
  last_node_id?: string | null;
  last_did?: string | null;
  last_bft_height?: number | null;
  status?: string;
  last_latency_ms?: number | null;
  latency_ms?: number | null;
  last_probed_at?: string | null;
  last_error?: string | null;
  created_at?: string;
  [key: string]: unknown;
}

export type ProviderKind = 'openai_compat' | 'anthropic' | 'gemini' | 'qdrant' | 'zenoh_rest';

export interface ProviderRecord {
  id: string;
  name: string;
  kind: ProviderKind | string;
  base_url: string;
  model?: string | null;
  has_api_key: boolean;
  key_hint?: string | null;
  enabled?: boolean;
  created_at?: string;
}

export interface DirectLinkMetric {
  link: string;
  up: boolean;
  round_trip_ms?: number | null;
  loss?: number | null;
}

export interface DirectLinkPeer {
  name: string;
  id: string;
  role: string;
  certificate_expires?: number;
  connected: boolean;
  via_relay: boolean;
  last_heard_ms?: number | null;
  links: DirectLinkMetric[];
}

export interface DirectLinkCounters {
  delivered: number;
  undelivered: number;
  missed: number;
  too_large: number;
  received: number;
  refused: number;
}

export interface LinksStatusResponse {
  enabled: boolean;
  device?: { id: string; name?: string | null };
  key_exprs?: string[];
  peers?: DirectLinkPeer[];
  events?: DirectLinkCounters;
}

export interface VoiceProbeResponse {
  transcript?: string;
  inferred_capability?: string;
  reply?: string;
  output_text?: string;
  selected_arm_id?: string;
  selected_arm_name?: string;
  stt_ms?: number | null;
  reported_stt_ms?: number | null;
  reason_ms?: number | null;
  measured_reason_ms?: number | null;
  route_ms?: number | null;
  tts_ms?: number | null;
  reported_tts_ms?: number | null;
  total_ms?: number;
  budget_ms?: number;
  budget?: {
    total_ms?: number;
    stt_ms?: number;
    reason_ms?: number;
    tts_ms?: number;
  };
  within_budget?: boolean;
  within_total_budget?: boolean;
  within_reason_budget?: boolean;
  headroom_ms?: number;
  rms?: number;
  vad_active?: boolean;
  zero_crossing_rate?: number;
  frame_duration_ms?: number;
  analysis?: {
    rms?: number;
    vad_active?: boolean;
    zero_crossing_rate?: number;
    frame_duration_ms?: number;
    [key: string]: unknown;
  };
  type?: string;
  code?: string;
  message?: string;
  [key: string]: unknown;
}

export interface AuditEntry {
  id: string;
  seq?: number;
  actor_id?: string | null;
  actor_username?: string | null;
  actor?: string | null;
  action: string;
  target?: string | null;
  resource?: string | null;
  outcome?: string;
  detail?: string | null;
  metadata?: unknown;
  entry_hash?: string;
  hash?: string;
  ip?: string | null;
  created_at: string;
}

export type SseEventKind = 'mesh' | 'link' | 'task' | 'bft' | 'ledger' | 'heartbeat';

export interface LiveStreamItem {
  uid: string;
  kind: SseEventKind;
  summary: string;
  armId?: string;
  receivedAt: string;
  payload: unknown;
}

export type OttiMood = 'calm' | 'thinking' | 'joy' | 'alert' | 'cozy';

export type StickerName =
  | 'routed'
  | 'consensus'
  | 'slashed'
  | 'compressed'
  | 'settled'
  | 'memory'
  | 'sandbox'
  | 'voice';

export type ViewId =
  | 'fabric'
  | 'router'
  | 'consensus'
  | 'codecs'
  | 'memory'
  | 'sandbox'
  | 'exchange'
  | 'protocols'
  | 'settings';
