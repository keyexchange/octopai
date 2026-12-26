// OctopAI v2.0.0 — Navigation registry & user-editable workbench starter inputs
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0
// Note: These are purely optional input templates for interactive forms, never runtime telemetry.

import type { GraphlinkMode, ProviderKind, RoutingStrategy, ViewId } from './types';

export type NavIconName =
  | 'network'
  | 'compass'
  | 'shield'
  | 'minimize'
  | 'layers'
  | 'box'
  | 'scale'
  | 'radio'
  | 'settings';

export interface NavItem {
  id: ViewId;
  label: string;
  shortLabel: string;
  icon: NavIconName;
  shortcut: string;
  subtitle: string;
}

export const NAV_ITEMS: ReadonlyArray<NavItem> = [
  {
    id: 'fabric',
    label: 'Fabric',
    shortLabel: 'Fabric',
    icon: 'network',
    shortcut: '1',
    subtitle: 'Live 8-arm topology, quorum health, and event stream',
  },
  {
    id: 'router',
    label: 'Router',
    shortLabel: 'Router',
    icon: 'compass',
    shortcut: '2',
    subtitle: 'Score all arms, dispatch tasks, and inspect signed receipts',
  },
  {
    id: 'consensus',
    label: 'Consensus',
    shortLabel: 'BFT',
    icon: 'shield',
    shortcut: '3',
    subtitle: 'Signed BFT rounds, Byzantine fault drills, and chain proof',
  },
  {
    id: 'codecs',
    label: 'Codecs',
    shortLabel: 'Codecs',
    icon: 'minimize',
    shortcut: '4',
    subtitle: 'TOON and Graphlink v2 compression workbench',
  },
  {
    id: 'memory',
    label: 'Memory',
    shortLabel: 'Memory',
    icon: 'layers',
    shortcut: '5',
    subtitle: 'Three-tier paged memory with binary prefilter search',
  },
  {
    id: 'sandbox',
    label: 'Sandbox',
    shortLabel: 'Wasm',
    icon: 'box',
    shortcut: '6',
    subtitle: 'Fuel-metered WebAssembly actor runner and module upload',
  },
  {
    id: 'exchange',
    label: 'Exchange',
    shortLabel: 'Exchange',
    icon: 'scale',
    shortcut: '7',
    subtitle: 'KeyExchange ledger, AP2 mandates, x402, and marketplace',
  },
  {
    id: 'protocols',
    label: 'Protocols',
    shortLabel: 'Protocols',
    icon: 'radio',
    shortcut: '8',
    subtitle: 'MCP 2026-07-28, A2A 1.0, mesh pub/sub, and 300 ms voice loop',
  },
  {
    id: 'settings',
    label: 'Settings',
    shortLabel: 'Settings',
    icon: 'settings',
    shortcut: '9',
    subtitle: 'Providers, API keys, account, users, and audit log',
  },
];

export const ROUTING_STRATEGIES: ReadonlyArray<{
  id: RoutingStrategy;
  label: string;
  hint: string;
}> = [
  { id: 'balanced', label: 'Balanced', hint: 'Blends trust, speed, cost, capability, and locality' },
  { id: 'lowest_latency', label: 'Lowest latency', hint: 'Favors the fastest responsive arm' },
  { id: 'lowest_cost', label: 'Lowest cost', hint: 'Minimizes KEX spend per task' },
  { id: 'highest_trust', label: 'Highest trust', hint: 'Prefers top reputation and clean history' },
  { id: 'privacy_first', label: 'Privacy first', hint: 'Prefers enclave and local-tier arms' },
];

export const CAPABILITY_OPTIONS: ReadonlyArray<{ id: string; label: string }> = [
  { id: '', label: 'Auto-detect from prompt' },
  { id: 'reason', label: 'reason · Coral' },
  { id: 'plan', label: 'plan · Coral' },
  { id: 'summarize', label: 'summarize · Coral' },
  { id: 'analyze', label: 'analyze · Coral' },
  { id: 'memory', label: 'memory · Nori' },
  { id: 'recall', label: 'recall · Nori' },
  { id: 'rag', label: 'rag · Nori' },
  { id: 'index', label: 'index · Nori' },
  { id: 'route', label: 'route · Vega' },
  { id: 'classify', label: 'classify · Vega' },
  { id: 'probe', label: 'probe · Vega' },
  { id: 'telemetry', label: 'telemetry · Vega' },
  { id: 'verify', label: 'verify · Kuro' },
  { id: 'bft', label: 'bft · Kuro' },
  { id: 'audit', label: 'audit · Kuro' },
  { id: 'policy', label: 'policy · Kuro' },
  { id: 'settle', label: 'settle · Saffron' },
  { id: 'price', label: 'price · Saffron' },
  { id: 'ledger', label: 'ledger · Saffron' },
  { id: 'mandate', label: 'mandate · Saffron' },
  { id: 'compress', label: 'compress · Pearl' },
  { id: 'toon', label: 'toon · Pearl' },
  { id: 'graphlink', label: 'graphlink · Pearl' },
  { id: 'delta', label: 'delta · Pearl' },
  { id: 'mcp', label: 'mcp · Tide' },
  { id: 'a2a', label: 'a2a · Tide' },
  { id: 'tools', label: 'tools · Tide' },
  { id: 'federate', label: 'federate · Tide' },
  { id: 'wasm', label: 'wasm · Ember' },
  { id: 'compute', label: 'compute · Ember' },
  { id: 'sandbox', label: 'sandbox · Ember' },
  { id: 'transform', label: 'transform · Ember' },
];

export const ROUTER_PROMPT_EXAMPLES: ReadonlyArray<{ label: string; prompt: string; capability: string }> = [
  {
    label: 'Memory paging',
    prompt: 'Compare tiered memory paging against monolithic context windows for edge agents.',
    capability: 'reason',
  },
  {
    label: 'BFT quorum check',
    prompt: 'Verify how an 8-validator BFT committee tolerates two equivocating arms and slashes stake.',
    capability: 'verify',
  },
  {
    label: 'Codec trade-off',
    prompt: 'Summarize when to pick TOON versus Graphlink v2 i8 delta packets between peers.',
    capability: 'compress',
  },
  {
    label: 'Escrow pricing',
    prompt: 'Outline a two-phase KEX escrow flow with a 5 percent parent provenance royalty.',
    capability: 'settle',
  },
];

export const TOON_EXAMPLE_INPUTS: ReadonlyArray<{ label: string; json: string }> = [
  {
    label: 'Arm roster',
    json: JSON.stringify(
      {
        fabric: 'keyexchange-local',
        protocol: 'toon-1.0',
        arms: [
          { id: 'arm-coral', role: 'reason', tier: 'core', fee_ukex: 1200 },
          { id: 'arm-nori', role: 'memory', tier: 'edge', fee_ukex: 600 },
          { id: 'arm-vega', role: 'route', tier: 'edge', fee_ukex: 400 },
          { id: 'arm-kuro', role: 'guard', tier: 'enclave', fee_ukex: 900 },
          { id: 'arm-saffron', role: 'ledger', tier: 'core', fee_ukex: 500 },
          { id: 'arm-pearl', role: 'codec', tier: 'edge', fee_ukex: 350 },
          { id: 'arm-tide', role: 'tools', tier: 'cloud', fee_ukex: 700 },
          { id: 'arm-ember', role: 'sandbox', tier: 'enclave', fee_ukex: 800 },
        ],
      },
      null,
      2,
    ),
  },
  {
    label: 'AP2 mandate',
    json: JSON.stringify(
      {
        scheme: 'ap2-intent',
        wallet: 'acct:operator',
        ceiling_ukex: 5000000,
        per_tx_ukex: 250000,
        categories: ['research', 'codec', 'compute'],
        ttl_seconds: 3600,
      },
      null,
      2,
    ),
  },
  {
    label: 'Nested config',
    json: JSON.stringify(
      {
        node: 'node-alpha',
        signatures: { classic: 'Ed25519', post_quantum: 'ML-DSA-65' },
        voice_budget_ms: { stt: 150, reason: 50, tts: 100 },
        flags: { require_bft: true, binary_prefilter: true },
      },
      null,
      2,
    ),
  },
];

export const CONTEXT_DELTA_EXAMPLE = {
  previous:
    'OctopAI routes work across eight autonomous arms on a shared local fabric.\n' +
    'Working memory keeps active turns inside a fixed token budget.\n' +
    'Archival records are compacted with TOON and LZ4 before resting on disk.\n' +
    'Current validator policy requires six of eight signatures to finalize.',
  current:
    'OctopAI routes work across eight autonomous arms on a shared local fabric.\n' +
    'Working memory keeps active turns inside a fixed token budget.\n' +
    'Archival records are compacted with TOON and LZ4 before resting on disk.\n' +
    'Current validator policy requires six of eight signatures to finalize.\n' +
    'New rule: attach an ML-DSA-65 checkpoint signature to every exported Merkle anchor.',
};

/**
 * Builds a deterministic sparse-drift vector pair for the user-editable Graphlink v2 input box.
 */
export function makeExampleVectorPair(dims = 64): { baseline: string; current: string } {
  const base: number[] = [];
  const next: number[] = [];
  for (let i = 0; i < dims; i += 1) {
    const saw = ((i * 7 + 3) % 19) / 10 - 0.9;
    const rounded = Number(saw.toFixed(3));
    base.push(rounded);
    if (i % 8 === 0) {
      const shift = i % 16 === 0 ? 0.42 : -0.35;
      next.push(Number((rounded + shift).toFixed(3)));
    } else if (i % 5 === 0) {
      next.push(Number((rounded + 0.002).toFixed(3)));
    } else {
      next.push(rounded);
    }
  }
  return { baseline: base.join(', '), current: next.join(', ') };
}

export const GRAPHLINK_MODES: ReadonlyArray<{ id: GraphlinkMode; label: string; hint: string }> = [
  { id: 'f32', label: 'f32', hint: 'Full 32-bit sparse delta' },
  { id: 'i8', label: 'i8', hint: '8-bit quantized delta' },
  { id: 'bit1', label: 'bit1', hint: '1-bit sign-packed delta' },
];

export const PROVIDER_KINDS: ReadonlyArray<{
  id: ProviderKind;
  label: string;
  placeholderUrl: string;
  placeholderModel: string;
  hint: string;
}> = [
  {
    id: 'openai_compat',
    label: 'OpenAI-compatible',
    placeholderUrl: 'http://127.0.0.1:11434/v1',
    placeholderModel: 'llama3.2',
    hint: 'Works with Ollama, llama.cpp, BitNet.cpp, mistral.rs, vLLM, and OpenAI.',
  },
  {
    id: 'anthropic',
    label: 'Anthropic',
    placeholderUrl: 'https://api.anthropic.com',
    placeholderModel: 'claude-sonnet-4-5',
    hint: 'Messages API adapter.',
  },
  {
    id: 'gemini',
    label: 'Gemini',
    placeholderUrl: 'https://generativelanguage.googleapis.com',
    placeholderModel: 'gemini-2.5-flash',
    hint: 'Gemini API adapter.',
  },
  {
    id: 'qdrant',
    label: 'Qdrant',
    placeholderUrl: 'http://127.0.0.1:6333',
    placeholderModel: 'octopai_memory',
    hint: 'Registration only for now; live vector sync is planned.',
  },
  {
    id: 'zenoh_rest',
    label: 'Zenoh REST',
    placeholderUrl: 'http://127.0.0.1:8001',
    placeholderModel: '',
    hint: 'Registration only for now; live REST forwarding is planned.',
  },
];

export const WASM_DEFAULT_ARGS: Record<string, string[]> = {
  fibonacci: ['20'],
  gcd: ['1071', '462'],
  dot_i32: ['3', '4', '5', '6'],
  route_score: ['9200', '8500', '7800'],
  fnv1a_step: ['-2128831035', '65'],
  mix32: ['42'],
  infinite_loop: ['1'],
};
