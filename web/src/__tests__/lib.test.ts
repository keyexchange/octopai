import { describe, expect, it, vi } from 'vitest';
import {
  armAvatarSrc,
  armStatusLabel,
  armStatusTone,
  assignableApiKeyRoles,
  buildPcmProbeFrame,
  bytesToBase64,
  clampPct,
  copyToClipboard,
  decodeBase64Json,
  deltaTone,
  downloadJsonFile,
  evaluatePassword,
  formatBytes,
  formatDateTime,
  formatKex,
  formatKexCompact,
  formatMs,
  formatPct,
  formatTime,
  formatUptime,
  formatUs,
  hasRole,
  isValidWasmHeader,
  latencyTone,
  metricToneClass,
  normalizeWasmExport,
  OCTO_UNIT_RING,
  ottiMoodSrc,
  parseKexToUkex,
  parseNumberVector,
  passRateTone,
  productPriceUkex,
  ringPoint,
  safeHexColor,
  safeHttpUrl,
  shortHash,
  stickerSrc,
  toneClass,
} from '../lib/format';
import { makeExampleVectorPair, NAV_ITEMS, PROVIDER_KINDS, ROUTING_STRATEGIES, TOON_EXAMPLE_INPUTS } from '../lib/presets';
import { parseSseEvent, SSE_EVENT_KINDS } from '../lib/sse';
import { applyTheme, readStoredTheme, THEME_STORAGE_KEY } from '../lib/theme';
import type { Product } from '../lib/types';

describe('format utilities', () => {
  it('computes exact ring coordinates and distributes >12 arms evenly', () => {
    expect(OCTO_UNIT_RING).toHaveLength(8);
    expect(ringPoint(0, 8)).toEqual(OCTO_UNIT_RING[0]);
    expect(ringPoint(8, 8)).toEqual(OCTO_UNIT_RING[0]);
    expect(ringPoint(3, 10)).toEqual({ dx: 1, dy: 0 });
    expect(ringPoint(0, 16).dx).toBeCloseTo(0, 6);
    expect(ringPoint(0, 16).dy).toBeCloseTo(-1, 6);
    expect(ringPoint(4, 16).dx).toBeCloseTo(1, 6);
    expect(ringPoint(4, 16).dy).toBeCloseTo(0, 6);
    expect(ringPoint(8, 16).dx).toBeCloseTo(0, 6);
    expect(ringPoint(8, 16).dy).toBeCloseTo(1, 6);
  });

  it('resolves brand SVG paths safely', () => {
    expect(armAvatarSrc('arm-coral')).toBe('/brand/svg/arm-coral.svg');
    expect(armAvatarSrc('arm-custom-99')).toBe('/brand/svg/logo-mark.svg');
    expect(ottiMoodSrc('joy')).toBe('/brand/svg/otti-joy.svg');
    expect(stickerSrc('settled')).toBe('/brand/svg/sticker-settled.svg');
  });

  it('formats and parses exact micro-KEX values', () => {
    expect(formatKex(null)).toBe('—');
    expect(formatKex(undefined)).toBe('—');
    expect(formatKex('')).toBe('—');
    expect(formatKex('not-a-number')).toBe('—');
    expect(formatKex(Number.NaN)).toBe('—');
    expect(formatKex(100_000_000)).toBe('100.00 KEX');
    expect(formatKex('1234567890', 0)).toBe('1,234 KEX');
    expect(formatKex(-25_500_000, 2)).toBe('-25.50 KEX');
    expect(formatKex(1200, 6)).toBe('0.001200 KEX');
    expect(formatKex(100_000_000, 9)).toBe('100.000000 KEX');

    expect(formatKexCompact(null)).toBe('—');
    expect(formatKexCompact('bad')).toBe('—');
    expect(formatKexCompact(0)).toBe('0.00 KEX');
    expect(formatKexCompact(1200)).toBe('0.0012 KEX');
    expect(formatKexCompact(1234)).toBe('0.001234 KEX');
    expect(formatKexCompact(25_000_000)).toBe('25.00 KEX');

    expect(parseKexToUkex('1.5')).toBe(1_500_000);
    expect(parseKexToUkex('0.0012')).toBe(1200);
    expect(parseKexToUkex('42')).toBe(42_000_000);
    expect(parseKexToUkex('-1')).toBeNull();
    expect(parseKexToUkex('1.1234567')).toBeNull();
    expect(parseKexToUkex('abc')).toBeNull();
    expect(parseKexToUkex('99999999999999999999')).toBeNull();
  });

  it('formats durations, bytes, percentages, timestamps, and hashes', () => {
    expect(formatMs(null)).toBe('No runs yet');
    expect(formatMs(undefined, '—')).toBe('—');
    expect(formatMs(0.45)).toBe('0.45 ms');
    expect(formatMs(14.23)).toBe('14.2 ms');
    expect(formatMs(245.8)).toBe('246 ms');

    expect(formatUs(null)).toBe('—');
    expect(formatUs(420)).toBe('420 µs');
    expect(formatUs(2500)).toBe('2.50 ms');

    expect(formatBytes(null)).toBe('—');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(-512)).toBe('-512 B');
    expect(formatBytes(2048)).toBe('2.0 KiB');
    expect(formatBytes(-2048)).toBe('-2.0 KiB');
    expect(formatBytes(2 * 1024 * 1024)).toBe('2.00 MiB');
    expect(formatBytes(-2 * 1024 * 1024)).toBe('-2.00 MiB');

    expect(formatPct(null)).toBe('—');
    expect(formatPct(42.36)).toBe('42.4%');

    expect(formatUptime(null)).toBe('—');
    expect(formatUptime(-5)).toBe('—');
    expect(formatUptime(9000)).toBe('9s');
    expect(formatUptime(125_000)).toBe('2m 5s');
    expect(formatUptime(3_720_000)).toBe('1h 2m');
    expect(formatUptime(90_000_000)).toBe('1d 1h');

    expect(formatTime(null)).toBe('—');
    expect(formatTime('not-a-date')).toBe('not-a-date');
    expect(formatTime('2026-12-16T03:00:00Z')).not.toBe('—');
    expect(formatDateTime(null)).toBe('—');
    expect(formatDateTime('bad-date')).toBe('bad-date');
    expect(formatDateTime('2026-12-16T03:00:00Z')).not.toBe('—');

    expect(shortHash(null)).toBe('—');
    expect(shortHash('short')).toBe('short');
    expect(shortHash('0123456789abcdef0123456789abcdef', 6, 4)).toBe('012345…cdef');
  });

  it('computes runtime polarity tones and arm statuses', () => {
    expect(toneClass('good')).toBe('tone-good');
    expect(metricToneClass('bad')).toBe('metric-bad');

    expect(passRateTone(null)).toBe('neutral');
    expect(passRateTone(0.9)).toBe('good');
    expect(passRateTone(0.75)).toBe('warn');
    expect(passRateTone(0.5)).toBe('bad');

    expect(deltaTone(null)).toBe('neutral');
    expect(deltaTone(12)).toBe('good');
    expect(deltaTone(-3)).toBe('bad');
    expect(deltaTone(0)).toBe('neutral');

    expect(latencyTone(null)).toBe('neutral');
    expect(latencyTone(100, 300)).toBe('good');
    expect(latencyTone(250, 300)).toBe('warn');
    expect(latencyTone(350, 300)).toBe('bad');

    expect(armStatusTone('healthy')).toBe('good');
    expect(armStatusTone('busy')).toBe('info');
    expect(armStatusTone('degraded')).toBe('warn');
    expect(armStatusTone('quarantined')).toBe('bad');
    expect(armStatusTone('other')).toBe('neutral');

    expect(armStatusLabel('healthy')).toBe('Healthy');
    expect(armStatusLabel('busy')).toBe('Busy');
    expect(armStatusLabel('degraded')).toBe('Degraded');
    expect(armStatusLabel('quarantined')).toBe('Quarantined');
    expect(armStatusLabel('custom')).toBe('custom');
    expect(armStatusLabel('')).toBe('Unknown');
  });

  it('checks RBAC roles and password strength', () => {
    expect(hasRole(null, 'viewer')).toBe(false);
    expect(hasRole('viewer', 'agent')).toBe(false);
    expect(hasRole('admin', 'operator')).toBe(true);
    expect(assignableApiKeyRoles('viewer')).toEqual(['viewer']);
    expect(assignableApiKeyRoles('agent')).toEqual(['viewer', 'agent']);
    expect(assignableApiKeyRoles('admin')).toEqual(['viewer', 'agent', 'operator', 'admin']);

    expect(evaluatePassword('').score).toBe(0);
    expect(evaluatePassword('short').score).toBe(1);
    expect(evaluatePassword('12345678901').hint).toContain('1 more character needed');
    expect(evaluatePassword('password1234').label).toBe('Too predictable');
    expect(evaluatePassword('aaaaaaaaaaaa').label).toBe('Too predictable');
    expect(evaluatePassword('abcdefghijkl').score).toBe(2);
    expect(evaluatePassword('Abcdefgh1234').score).toBe(3);
    expect(evaluatePassword('Pelagic-Reef-Otti-2026!').score).toBe(4);
  });

  it('validates colors, URLs, wasm headers, base64, vectors, and PCM frames', () => {
    expect(safeHexColor('#F06449')).toBe('#F06449');
    expect(safeHexColor('javascript:alert(1)')).toBe('#2DD4BF');
    expect(safeHexColor(null)).toBe('#2DD4BF');

    expect(safeHttpUrl('https://keyexchange.org/docs')).toBe('https://keyexchange.org/docs');
    expect(safeHttpUrl('http://127.0.0.1:8080')).toBe('http://127.0.0.1:8080/');
    expect(safeHttpUrl('javascript:void(0)')).toBeNull();
    expect(safeHttpUrl('not a url')).toBeNull();
    expect(safeHttpUrl(null)).toBeNull();

    const validWasm = new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);
    expect(isValidWasmHeader(validWasm)).toBe(true);
    expect(isValidWasmHeader(new Uint8Array([0, 1, 2]))).toBe(false);
    expect(isValidWasmHeader(new Uint8Array([1, 0x61, 0x73, 0x6d, 1, 0, 0, 0]))).toBe(false);
    expect(bytesToBase64(validWasm)).toBe('AGFzbQEAAAA=');

    expect(decodeBase64Json(btoa('{"ok":true}'))).toEqual({ ok: true });
    expect(decodeBase64Json(bytesToBase64(new TextEncoder().encode('{"note":"café — ∞"}')))).toEqual({
      note: 'café — ∞',
    });
    expect(decodeBase64Json('!!!invalid!!!')).toBeNull();

    const prod = { base_price_ukex: 100 } as Product;
    expect(productPriceUkex(prod)).toBe(100);
    expect(productPriceUkex({ ...prod, dynamic_price_ukex: 250 })).toBe(250);

    expect(normalizeWasmExport('fibonacci(n: i32) -> i64')).toEqual({
      name: 'fibonacci',
      params: ['n: i32'],
      results: ['i64'],
    });
    expect(normalizeWasmExport('ping()')).toEqual({ name: 'ping', params: [], results: [] });
    expect(normalizeWasmExport('raw_fn')).toEqual({ name: 'raw_fn', params: [], results: [] });
    expect(normalizeWasmExport({ name: 'add', param_count: 2 })).toEqual({
      name: 'add',
      params: ['arg0: i32', 'arg1: i32'],
      results: [],
    });
    expect(normalizeWasmExport({ name: 'noop' })).toEqual({ name: 'noop', params: [], results: [] });

    expect(parseNumberVector('').vector).toBeNull();
    expect(parseNumberVector('[]').vector).toBeNull();
    expect(parseNumberVector('1, abc, 3').vector).toBeNull();
    expect(parseNumberVector('[1, 2.5, -3]').vector).toEqual([1, 2.5, -3]);

    const pcm = buildPcmProbeFrame(320);
    expect(pcm.byteLength).toBe(640);

    expect(clampPct(Number.NaN)).toBe(0);
    expect(clampPct(-10)).toBe(0);
    expect(clampPct(150)).toBe(100);
    expect(clampPct(42)).toBe(42);
  });

  it('handles clipboard and JSON download safely', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: vi.fn().mockResolvedValue(undefined) },
    });
    expect(await copyToClipboard('hello')).toBe(true);

    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: vi.fn().mockRejectedValue(new Error('denied')) },
    });
    expect(await copyToClipboard('hello')).toBe(false);

    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    });
    expect(await copyToClipboard('hello')).toBe(false);

    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
    const revokeSpy = vi.spyOn(URL, 'revokeObjectURL');
    downloadJsonFile('../anchor.json', { root: 'abc' });
    expect(clickSpy).toHaveBeenCalledTimes(1);
    expect(revokeSpy).toHaveBeenCalledTimes(1);
  });
});

describe('presets, sse, and theme helpers', () => {
  it('provides valid presets and deterministic vector pairs', () => {
    expect(NAV_ITEMS).toHaveLength(9);
    expect(ROUTING_STRATEGIES).toHaveLength(5);
    expect(PROVIDER_KINDS).toHaveLength(5);
    for (const ex of TOON_EXAMPLE_INPUTS) {
      expect(() => JSON.parse(ex.json)).not.toThrow();
    }
    const pair = makeExampleVectorPair(16);
    expect(parseNumberVector(pair.baseline).vector).toHaveLength(16);
    expect(parseNumberVector(pair.current).vector).toHaveLength(16);
    expect(pair.baseline).not.toBe(pair.current);
  });

  it('parses all SSE event kinds including wrapped MeshEvent envelopes and BFT slashes', () => {
    expect(SSE_EVENT_KINDS).toEqual(['mesh', 'link', 'task', 'bft', 'ledger', 'heartbeat']);
    expect(parseSseEvent('task', JSON.stringify({ selected_arm_id: 'arm-coral', selected_arm_name: 'Coral', status: 'completed' }))).toMatchObject({
      summary: 'Task completed on Coral',
      armId: 'arm-coral',
    });
    expect(
      parseSseEvent(
        'task',
        JSON.stringify({
          id: 'ev-1',
          key_expr: 'octopai/tasks/tsk-1',
          payload: { selected_arm_id: 'arm-vega', selected_arm_name: 'Vega', status: 'completed' },
          created_at: '2026-12-22T00:00:00Z',
        }),
      ),
    ).toMatchObject({
      summary: 'Task completed on Vega',
      armId: 'arm-vega',
    });
    expect(parseSseEvent('task', JSON.stringify({ arm_id: 'arm-nori' })).armId).toBe('arm-nori');
    expect(parseSseEvent('bft', JSON.stringify({ height: 3, topic: 'policy', proposer_id: 'arm-kuro' }))).toMatchObject({
      summary: 'BFT block #3 finalized · policy',
      armId: 'arm-kuro',
    });
    expect(
      parseSseEvent(
        'bft',
        JSON.stringify({
          id: 'ev-2',
          key_expr: 'octopai/bft/slash',
          payload: {
            kind: 'slash',
            validator_id: 'arm-kuro',
            validator_name: 'Kuro',
            slashed_ukex: 2_000_000,
            reason: 'equivocation',
          },
          created_at: '2026-12-22T00:00:00Z',
        }),
      ),
    ).toMatchObject({
      summary: 'Slashed Kuro for 2.00 KEX (equivocation)',
      armId: 'arm-kuro',
    });
    expect(parseSseEvent('bft', JSON.stringify({ committed: false })).summary).toContain('refused');
    expect(parseSseEvent('ledger', JSON.stringify({ from_account: 'a', to_account: 'b', memo: 'fee' })).summary).toBe('a → b · fee');
    expect(
      parseSseEvent(
        'ledger',
        JSON.stringify({
          id: 'ev-3',
          key_expr: 'octopai/ledger/transfer',
          payload: { from: 'acct:operator', to: 'acct:arm-coral', memo: 'bounty' },
          created_at: '2026-12-22T00:00:00Z',
        }),
      ).summary,
    ).toBe('acct:operator → acct:arm-coral · bounty');
    expect(
      parseSseEvent(
        'ledger',
        JSON.stringify({
          id: 'ev-4',
          key_expr: 'octopai/marketplace/purchase',
          payload: { buyer: 'acct:operator', title: 'Edge Brief', amount_ukex: 1_500_000 },
          created_at: '2026-12-22T00:00:00Z',
        }),
      ).summary,
    ).toBe('acct:operator purchased Edge Brief (1.50 KEX)');
    expect(parseSseEvent('ledger', JSON.stringify({})).summary).toBe('Ledger: entry posted');
    expect(parseSseEvent('mesh', JSON.stringify({ key_expr: 'octopai/ping' })).summary).toBe('Published octopai/ping');
    expect(parseSseEvent('mesh', JSON.stringify({})).summary).toBe('Published octopai/mesh');
    expect(
      parseSseEvent('link', JSON.stringify({ key_expr: 'octopai/ping', payload: { from: 'node-2', payload: {} } })).summary,
    ).toBe('node-2 sent octopai/ping');
    expect(parseSseEvent('link', 'not-json').summary).toBe('Another node sent an event');
    expect(parseSseEvent('heartbeat', 'plain-text').summary).toBe('Node heartbeat');
    expect(parseSseEvent('mesh', 'not-json').payload).toBe('not-json');
  });

  it('reads and persists only octopai-theme in localStorage', () => {
    expect(readStoredTheme()).toBe('dark');
    applyTheme('light');
    expect(document.documentElement.getAttribute('data-theme')).toBe('light');
    expect(window.localStorage.getItem(THEME_STORAGE_KEY)).toBe('light');
    expect(readStoredTheme()).toBe('light');

    window.localStorage.clear();
    vi.spyOn(window, 'matchMedia').mockReturnValue({ matches: true } as MediaQueryList);
    expect(readStoredTheme()).toBe('light');

    vi.spyOn(window.localStorage, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(window.localStorage, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    expect(readStoredTheme()).toBe('light');
    expect(() => applyTheme('dark')).not.toThrow();
  });
});
