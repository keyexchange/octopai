// @vitest-environment node
// OctopAI v2.0.0 — Dependency security, preset URL, and metadata regression gates
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { describe, expect, it } from 'vitest';
import indexHtml from '../../index.html?raw';
import pkgRaw from '../../package.json?raw';
import { CAPABILITY_OPTIONS, NAV_ITEMS, PROVIDER_KINDS } from '../lib/presets';

function parseSemver(raw: string): [number, number, number] {
  const clean = raw.replace(/^[^0-9]*/, '');
  const [major, minor, patch] = clean.split('.').map((n) => Number.parseInt(n, 10));
  return [major || 0, minor || 0, patch || 0];
}

function semverGte(actual: string, minimum: string): boolean {
  const a = parseSemver(actual);
  const b = parseSemver(minimum);
  for (let i = 0; i < 3; i += 1) {
    if (a[i] !== b[i]) return a[i] > b[i];
  }
  return true;
}

describe('security, dependency, and preset invariants', () => {
  const pkg = JSON.parse(pkgRaw) as {
    version: string;
    description: string;
    dependencies: Record<string, string>;
    devDependencies: Record<string, string>;
  };

  it('pins patched Vite (>=7.3.8), Vitest (>=3.2.5), and React (>=19.1.10) and keeps the description in step with the version', () => {
    expect(pkg.version).toMatch(/^\d+\.\d+\.\d+$/);
    expect(semverGte(pkg.version, '1.1.1')).toBe(true);
    expect(pkg.description).toContain(`v${pkg.version}`);
    expect(semverGte(pkg.devDependencies.vite, '7.3.8')).toBe(true);
    expect(semverGte(pkg.devDependencies.vitest, '3.2.5')).toBe(true);
    expect(semverGte(pkg.devDependencies['@vitest/coverage-v8'], '3.2.5')).toBe(true);
    expect(semverGte(pkg.dependencies.react, '19.1.10')).toBe(true);
    expect(semverGte(pkg.dependencies['react-dom'], '19.1.10')).toBe(true);
  });

  it('uses clean Anthropic and Gemini base URLs without trailing /v1 or /v1beta', () => {
    const anthropic = PROVIDER_KINDS.find((p) => p.id === 'anthropic');
    const gemini = PROVIDER_KINDS.find((p) => p.id === 'gemini');
    expect(anthropic?.placeholderUrl).toBe('https://api.anthropic.com');
    expect(anthropic?.placeholderUrl.endsWith('/v1')).toBe(false);
    expect(gemini?.placeholderUrl).toBe('https://generativelanguage.googleapis.com');
    expect(gemini?.placeholderUrl.endsWith('/v1beta')).toBe(false);
  });

  it('exposes all 32 canonical capabilities and zero decorative emojis in NAV_ITEMS', () => {
    const ids = new Set(CAPABILITY_OPTIONS.map((c) => c.id).filter(Boolean));
    expect(ids.size).toBe(32);
    for (const required of [
      'delta',
      'federate',
      'index',
      'ledger',
      'mandate',
      'policy',
      'probe',
      'rag',
      'sandbox',
      'telemetry',
      'tools',
      'transform',
    ]) {
      expect(ids.has(required)).toBe(true);
    }
    for (const item of NAV_ITEMS) {
      expect('emoji' in item).toBe(false);
      expect(item.icon).toBeTruthy();
    }
  });

  it('sets no-referrer meta policy in index.html', () => {
    expect(indexHtml).toContain('<meta name="referrer" content="no-referrer" />');
  });
});
