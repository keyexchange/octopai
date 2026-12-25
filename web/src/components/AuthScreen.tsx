// OctopAI v1.1.1 — Split-panel first-run setup & sign-in screen
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useState, type FormEvent } from 'react';
import { BookOpen, Lock, Moon, RefreshCw, ShieldCheck, Sun, UserPlus } from 'lucide-react';
import { api, errorMessage } from '../lib/api';
import { evaluatePassword, formatUptime } from '../lib/format';
import type { ThemeMode } from '../lib/theme';
import type { NodeStatus, UserProfile } from '../lib/types';
import {
  ErrorBanner,
  PasswordMeter,
  StatusPill,
  TabList,
  tabPanelProps,
  type TabDef,
} from './Primitives';

interface AuthScreenProps {
  status: NodeStatus | null;
  statusError: string | null;
  setupRequired: boolean;
  theme: ThemeMode;
  onToggleTheme: () => void;
  onRetryStatus: () => void;
  onAuthenticated: (user: UserProfile) => void;
}

const AUTH_TABS: ReadonlyArray<TabDef<'login' | 'register'>> = [
  { id: 'login', label: 'Sign In' },
  { id: 'register', label: 'Create Workspace' },
];

export function AuthScreen({
  status,
  statusError,
  setupRequired,
  theme,
  onToggleTheme,
  onRetryStatus,
  onAuthenticated,
}: AuthScreenProps) {
  const [mode, setMode] = useState<'login' | 'register'>('login');
  const [username, setUsername] = useState('');
  const [displayName, setDisplayName] = useState('');
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);

  const canRegister = status?.allow_public_registration !== false;
  const activeMode = canRegister ? mode : 'login';
  const isCreating = setupRequired || activeMode === 'register';
  const pwStrength = evaluatePassword(password);
  const showTabs = !setupRequired && canRegister;

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setFormError(null);
    const cleanUser = username.trim();
    const cleanName = displayName.trim() || cleanUser;

    if (!cleanUser) {
      setFormError('Please enter a username.');
      return;
    }
    if (isCreating && password.length < 12) {
      setFormError('Password must be at least 12 characters long.');
      return;
    }
    if (isCreating && password.length > 256) {
      setFormError('Password must be 256 characters or fewer.');
      return;
    }

    setBusy(true);
    try {
      const res = setupRequired
        ? await api.setup({ username: cleanUser, display_name: cleanName, password })
        : activeMode === 'register'
          ? await api.register({ username: cleanUser, display_name: cleanName, password })
          : await api.login({ username: cleanUser, password });
      setPassword('');
      onAuthenticated(res.user);
    } catch (err) {
      setFormError(errorMessage(err, 'Authentication failed.'));
    } finally {
      setBusy(false);
    }
  };

  const heroSrc = theme === 'dark' ? '/brand/hero-dark.jpg' : '/brand/hero-light.jpg';
  const wordmarkSrc =
    theme === 'dark' ? '/brand/svg/logo-wordmark-dark.svg' : '/brand/svg/logo-wordmark-light.svg';

  return (
    <main className="min-h-screen grid grid-cols-1 lg:grid-cols-12">
      {/* Left showcase panel */}
      <section className="relative lg:col-span-7 flex flex-col justify-between overflow-hidden border-b lg:border-b-0 lg:border-r border-[var(--border)] p-6 sm:p-10">
        <div className="relative z-10 flex items-center justify-between gap-4">
          <img src={wordmarkSrc} alt="OctopAI" className="h-11 w-auto" />
          <a href="/docs/" className="octo-btn octo-btn-sm">
            <BookOpen className="h-3.5 w-3.5" />
            Interactive Docs
          </a>
        </div>

        <div className="relative z-10 my-8 flex flex-col items-center">
          <div className="relative w-full max-w-2xl overflow-hidden rounded-3xl border border-[var(--border)] shadow-2xl">
            <img
              src={heroSrc}
              alt="Otti, the eight-armed OctopAI mascot surrounded by glowing capability nodes"
              className="w-full aspect-video object-cover block"
            />
            <div className="pointer-events-none absolute inset-x-0 bottom-0 h-20 bg-gradient-to-t from-[var(--bg-canvas)]/70 to-transparent" />
            <div className="absolute bottom-3 left-3 flex items-center gap-2 rounded-full border border-[var(--border-strong)] bg-[var(--bg-glass)] px-3 py-1 backdrop-blur-md">
              <img
                src={status && status.arms_quarantined > 0 ? '/brand/svg/otti-alert.svg' : '/brand/svg/otti-calm.svg'}
                alt=""
                className="h-5 w-5 rounded-full"
              />
              <span className="text-xs font-semibold text-ink">
                {status ? `${status.fabric_name} · ${status.node_id}` : 'Connecting to node…'}
              </span>
            </div>
          </div>

          <div className="mt-6 max-w-2xl w-full space-y-3">
            <h1 className="font-display text-3xl sm:text-4xl font-bold text-ink leading-tight">
              Eight autonomous arms. One verifiable mind.
            </h1>
            <p className="text-sm text-muted leading-relaxed">
              Route cognitive work across signed local actors, reach Byzantine fault-tolerant
              consensus, page memory across three tiers, run fuel-metered Wasm modules, and settle
              every step in a double-entry KeyExchange ledger.
            </p>
          </div>
        </div>

        {/* Live public node status pills */}
        <div className="relative z-10 space-y-2.5">
          {status ? (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <StatusPill tone={status.arms_healthy >= status.bft_quorum_size ? 'good' : 'bad'}>
                  {status.arms_healthy}/{status.arms_total} arms healthy
                </StatusPill>
                <StatusPill tone="info">
                  Quorum {status.bft_quorum_size}/{status.arms_total} · f={status.bft_fault_tolerance_f}
                </StatusPill>
                <StatusPill tone="indigo">
                  <ShieldCheck className="h-3.5 w-3.5" />
                  {status.pq_algorithm}
                </StatusPill>
                <StatusPill tone={status.ledger_balanced ? 'good' : 'bad'}>
                  {status.ledger_balanced ? 'Ledger balanced' : 'Ledger imbalance'}
                </StatusPill>
                <StatusPill tone="neutral">Up {formatUptime(status.uptime_ms)}</StatusPill>
              </div>
              <div className="flex flex-wrap items-center gap-1.5 text-[11px] font-mono text-muted">
                <span className="octo-pill">MCP {status.protocols.mcp}</span>
                <span className="octo-pill">A2A {status.protocols.a2a}</span>
                <span className="octo-pill">x402 {status.protocols.x402}</span>
                <span className="octo-pill">AP2 {status.protocols.ap2}</span>
                <span className="octo-pill">TOON {status.protocols.toon}</span>
                <span className="octo-pill">Graphlink {status.protocols.graphlink}</span>
              </div>
            </>
          ) : statusError ? (
            <ErrorBanner title="Node status unavailable" message={statusError} onRetry={onRetryStatus} />
          ) : (
            <div className="flex items-center gap-2 text-xs text-muted">
              <RefreshCw className="h-3.5 w-3.5 animate-spin" />
              Reading live node status…
            </div>
          )}
        </div>
      </section>

      {/* Right auth form panel */}
      <section className="lg:col-span-5 flex flex-col justify-between p-6 sm:p-10 bg-[var(--bg-surface)]/70 backdrop-blur-sm">
        <div className="flex items-center justify-between">
          <span className="text-xs font-mono text-muted">
            {status ? `OctopAI v${status.version}` : 'OctopAI'}
          </span>
          <button
            type="button"
            onClick={onToggleTheme}
            className="octo-btn octo-btn-sm"
            aria-label={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
          >
            {theme === 'dark' ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
            {theme === 'dark' ? 'Alabaster Reef' : 'Pelagic Twilight'}
          </button>
        </div>

        <div className="mx-auto my-8 w-full max-w-sm octo-view-enter">
          <div className="mb-6 flex items-center gap-3.5">
            <img
              src={setupRequired ? '/brand/svg/otti-joy.svg' : '/brand/svg/logo-mark.svg'}
              alt="Otti"
              width={56}
              height={56}
              className="h-14 w-14 octo-breathe shrink-0"
            />
            <div>
              <h2 className="font-display text-2xl font-bold text-ink">
                {setupRequired
                  ? 'Create Admin Account'
                  : activeMode === 'login'
                    ? 'Welcome back'
                    : 'Create Workspace'}
              </h2>
              <p className="text-xs text-muted mt-0.5">
                {setupRequired
                  ? 'First boot detected. Set up the initial administrator for this node.'
                  : activeMode === 'login'
                    ? 'Sign in with your node account to open the Studio.'
                    : 'Starts an isolated operator workspace with its own KEX wallet.'}
              </p>
            </div>
          </div>

          {showTabs ? (
            <TabList
              idBase="auth"
              label="Sign in or create a workspace"
              tabs={AUTH_TABS}
              active={activeMode}
              onChange={(next) => {
                setMode(next);
                setFormError(null);
              }}
              className="octo-tabs mb-5 w-full grid grid-cols-2"
              tabClassName="octo-tab justify-center"
            />
          ) : null}

          {formError ? (
            <div className="mb-4">
              <ErrorBanner title="Check your details" message={formError} />
            </div>
          ) : null}

          <div {...(showTabs ? tabPanelProps('auth', activeMode) : {})}>
          <form onSubmit={handleSubmit} className="space-y-4" noValidate>
            <div>
              <label htmlFor="auth-username" className="octo-label">
                Username
              </label>
              <input
                id="auth-username"
                name="username"
                type="text"
                autoComplete="username"
                required
                className="octo-input"
                placeholder="e.g. ash"
                value={username}
                onChange={(e) => setUsername(e.target.value)}
              />
            </div>

            {isCreating ? (
              <div>
                <label htmlFor="auth-display" className="octo-label">
                  Display name
                </label>
                <input
                  id="auth-display"
                  name="display_name"
                  type="text"
                  autoComplete="name"
                  className="octo-input"
                  placeholder="e.g. Ash Mozano"
                  value={displayName}
                  onChange={(e) => setDisplayName(e.target.value)}
                />
              </div>
            ) : null}

            <div>
              <label htmlFor="auth-password" className="octo-label">
                Password
              </label>
              <input
                id="auth-password"
                name="password"
                type="password"
                autoComplete={isCreating ? 'new-password' : 'current-password'}
                required
                minLength={isCreating ? 12 : undefined}
                maxLength={256}
                className="octo-input"
                placeholder={isCreating ? 'At least 12 characters' : 'Enter your password'}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
              />
              {isCreating ? <PasswordMeter password={password} /> : null}
            </div>

            <button
              type="submit"
              className="octo-btn octo-btn-primary w-full py-2.5"
              disabled={busy || (isCreating && !pwStrength.meetsMinLength && password.length > 0)}
            >
              {isCreating ? <UserPlus className="h-4 w-4" /> : <Lock className="h-4 w-4" />}
              {busy
                ? isCreating
                ? 'Creating account…'
                : 'Signing in…'
                : setupRequired
                  ? 'Create Admin Account'
                  : activeMode === 'login'
                    ? 'Sign In'
                    : 'Create Workspace'}
            </button>
          </form>
          </div>

          <p className="mt-5 text-[11px] text-muted leading-relaxed text-center">
            Sessions use HttpOnly, SameSite=Lax cookies and per-request CSRF tokens kept in memory
            only. No credentials are saved in browser storage.
          </p>
        </div>

        <footer className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-muted">
          <span>
            <a
              href="https://github.com/amozano"
              target="_blank"
              rel="noreferrer"
              className="underline"
            >
              Ash Mozano
            </a>{' '}
            and{' '}
            <a
              href="https://github.com/maehluml"
              target="_blank"
              rel="noreferrer"
              className="underline"
            >
              Lars Mæhlum
            </a>
          </span>
          <span>Apache-2.0 · KeyExchange.org</span>
        </footer>
      </section>
    </main>
  );
}
