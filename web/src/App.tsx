// OctopAI v2.0.0 — Main Studio Application Shell
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  Activity,
  BookOpen,
  LogOut,
  Menu,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  Search,
  Send,
  Sun,
  X,
} from 'lucide-react';
import { ArmInspectorDrawer } from './components/ArmInspectorDrawer';
import { AuthScreen } from './components/AuthScreen';
import { CommandPalette } from './components/CommandPalette';
import { Drawer, hasOpenDialog, useDialogFocusTrap } from './components/Modal';
import { EmptyState, LoadingBlock, NavIcon, StatusPill } from './components/Primitives';
import { ToastHost, type NotifyFn, type ToastItem } from './components/ToastHost';
import { api, clearCsrfToken, errorMessage, setUnauthorizedHandler } from './lib/api';
import { formatTime, ottiMoodSrc } from './lib/format';
import { NAV_ITEMS } from './lib/presets';
import { parseSseEvent, SSE_EVENT_KINDS } from './lib/sse';
import { applyTheme, readStoredTheme, type ThemeMode } from './lib/theme';
import type {
  ArmSummary,
  LiveStreamItem,
  NodeStatus,
  OttiMood,
  QuorumInfo,
  UserProfile,
  ViewId,
} from './lib/types';
import { CodecsView } from './views/CodecsView';
import { ConsensusView } from './views/ConsensusView';
import { ExchangeView } from './views/ExchangeView';
import { FabricView } from './views/FabricView';
import { MemoryView } from './views/MemoryView';
import { ProtocolsView } from './views/ProtocolsView';
import { RouterView } from './views/RouterView';
import { SandboxView } from './views/SandboxView';
import { SettingsView } from './views/SettingsView';

let toastSeq = 0;

function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target.isContentEditable;
}

/**
 * Slide-in navigation for small screens. It is a modal dialog: focus moves into it when it
 * opens, Tab stays inside it, Escape closes it, and focus returns to the menu button.
 */
function MobileNavOverlay({ onClose, children }: { onClose: () => void; children: ReactNode }) {
  const panelRef = useRef<HTMLElement | null>(null);
  useDialogFocusTrap(true, panelRef, onClose);
  return (
    <div
      className="fixed inset-0 z-50 flex lg:hidden bg-black/50"
      role="presentation"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <aside
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label="Navigation menu"
        tabIndex={-1}
        className="h-full w-64 bg-[var(--bg-surface)] border-r border-[var(--border)]"
      >
        {children}
      </aside>
    </div>
  );
}

export function App() {
  const [theme, setTheme] = useState<ThemeMode>(() => readStoredTheme());
  const [booting, setBooting] = useState(true);
  const [status, setStatus] = useState<NodeStatus | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [setupRequired, setSetupRequired] = useState(false);
  const [user, setUser] = useState<UserProfile | null>(null);

  const [arms, setArms] = useState<ArmSummary[]>([]);
  const [quorum, setQuorum] = useState<QuorumInfo | null>(null);
  const [armsError, setArmsError] = useState<string | null>(null);
  const [selectedArmId, setSelectedArmId] = useState<string | null>(null);
  const [activeArmIds, setActiveArmIds] = useState<Set<string>>(() => new Set());

  const [view, setView] = useState<ViewId>('fabric');
  const [routerCap, setRouterCap] = useState('');
  const [collapsed, setCollapsed] = useState(false);
  const [mobileNavOpen, setMobileNavOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [activityOpen, setActivityOpen] = useState(false);
  const [userMenuOpen, setUserMenuOpen] = useState(false);

  const [sseState, setSseState] = useState<'connecting' | 'live' | 'reconnecting'>('connecting');
  const [events, setEvents] = useState<LiveStreamItem[]>([]);
  const [moodOverride, setMoodOverride] = useState<OttiMood | null>(null);
  const moodTimerRef = useRef<number | null>(null);
  const toastTimersRef = useRef<Map<string, number>>(new Map());
  const pulseTimersRef = useRef<Map<string, number>>(new Map());
  const [toasts, setToasts] = useState<ToastItem[]>([]);

  useEffect(() => {
    const toastTimers = toastTimersRef.current;
    const pulseTimers = pulseTimersRef.current;
    return () => {
      if (moodTimerRef.current !== null) window.clearTimeout(moodTimerRef.current);
      for (const timer of toastTimers.values()) window.clearTimeout(timer);
      toastTimers.clear();
      for (const timer of pulseTimers.values()) window.clearTimeout(timer);
      pulseTimers.clear();
    };
  }, []);

  useEffect(() => {
    applyTheme(theme);
  }, [theme]);

  const toggleTheme = useCallback(() => {
    setTheme((prev) => (prev === 'dark' ? 'light' : 'dark'));
  }, []);

  const dismissToast = useCallback((id: string) => {
    const existing = toastTimersRef.current.get(id);
    if (existing !== undefined) {
      window.clearTimeout(existing);
      toastTimersRef.current.delete(id);
    }
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const notify = useCallback<NotifyFn>((input) => {
    toastSeq += 1;
    const id = `toast-${Date.now()}-${toastSeq}`;
    setToasts((prev) => [...prev.slice(-4), { ...input, id }]);
    const timer = window.setTimeout(() => {
      toastTimersRef.current.delete(id);
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 5200);
    toastTimersRef.current.set(id, timer);
  }, []);

  const flashMood = useCallback((next: OttiMood) => {
    setMoodOverride(next);
    if (moodTimerRef.current !== null) window.clearTimeout(moodTimerRef.current);
    if (next !== 'thinking') {
      moodTimerRef.current = window.setTimeout(() => setMoodOverride(null), 3600);
    }
  }, []);

  const pulseArm = useCallback((armId: string) => {
    if (!armId) return;
    setActiveArmIds((prev) => {
      const next = new Set(prev);
      next.add(armId);
      return next;
    });
    const prevTimer = pulseTimersRef.current.get(armId);
    if (prevTimer !== undefined) window.clearTimeout(prevTimer);
    const timer = window.setTimeout(() => {
      pulseTimersRef.current.delete(armId);
      setActiveArmIds((prev) => {
        if (!prev.has(armId)) return prev;
        const next = new Set(prev);
        next.delete(armId);
        return next;
      });
    }, 2800);
    pulseTimersRef.current.set(armId, timer);
  }, []);

  const refreshStatus = useCallback(async () => {
    try {
      const s = await api.getStatus();
      setStatus(s);
      setStatusError(null);
      setSetupRequired(s.setup_required);
    } catch (err) {
      setStatusError(errorMessage(err));
    }
  }, []);

  const refreshArms = useCallback(async () => {
    try {
      const res = await api.getArms();
      setArms(res.arms ?? []);
      setQuorum(res.quorum ?? null);
      setArmsError(null);
    } catch (err) {
      setArmsError(errorMessage(err));
    }
  }, []);

  const refreshAll = useCallback(async () => {
    await Promise.all([refreshStatus(), refreshArms()]);
  }, [refreshStatus, refreshArms]);

  // Initial bootstrap: status, CSRF token, and current session
  const bootstrap = useCallback(async () => {
    const [stRes, meRes] = await Promise.allSettled([api.getStatus(), api.getMe(), api.getCsrf()]);
    if (stRes.status === 'fulfilled') {
      setStatus(stRes.value);
      setStatusError(null);
      setSetupRequired(stRes.value.setup_required);
    } else {
      setStatusError(errorMessage(stRes.reason));
    }
    if (meRes.status === 'fulfilled') {
      setSetupRequired(meRes.value.setup_required);
      setUser(meRes.value.authenticated ? meRes.value.user : null);
    }
    setBooting(false);
  }, []);

  useEffect(() => {
    void bootstrap();
  }, [bootstrap]);

  const clearSessionState = useCallback(() => {
    setUser(null);
    setArms([]);
    setQuorum(null);
    setArmsError(null);
    setEvents([]);
    setSelectedArmId(null);
    setRouterCap('');
    setMoodOverride(null);
    setPaletteOpen(false);
    setActivityOpen(false);
    setUserMenuOpen(false);
    setMobileNavOpen(false);
    clearCsrfToken();
  }, []);

  // When the server says the session is gone, return to sign-in and say why (once).
  const userRef = useRef<UserProfile | null>(null);
  userRef.current = user;
  const expireSession = useCallback(() => {
    const wasSignedIn = userRef.current !== null;
    userRef.current = null;
    clearSessionState();
    if (wasSignedIn) {
      notify({
        title: 'Session expired',
        message: 'Sign in again to continue.',
        tone: 'warn',
      });
    }
  }, [clearSessionState, notify]);

  useEffect(() => {
    setUnauthorizedHandler(expireSession);
    return () => setUnauthorizedHandler(null);
  }, [expireSession]);

  // Load arms & subscribe to live SSE stream when authenticated (with exponential backoff if closed)
  useEffect(() => {
    if (!user) return undefined;
    void refreshAll();
    if (typeof EventSource === 'undefined') {
      setSseState('reconnecting');
      return undefined;
    }

    let cancelled = false;
    let currentEs: EventSource | null = null;
    let reconnectTimer: number | null = null;
    let retryDelayMs = 1000;
    let listeners: Array<[string, (ev: Event) => void]> = [];

    const teardownEs = () => {
      if (currentEs) {
        for (const [kind, handler] of listeners) {
          currentEs.removeEventListener(kind, handler);
        }
        currentEs.close();
        currentEs = null;
        listeners = [];
      }
    };

    const connect = () => {
      if (cancelled) return;
      setSseState('connecting');
      const es = new EventSource('/api/v1/events', { withCredentials: true });
      currentEs = es;
      es.onopen = () => {
        if (cancelled) return;
        retryDelayMs = 1000;
        setSseState('live');
      };
      es.onerror = () => {
        if (cancelled) return;
        setSseState('reconnecting');
        if (es.readyState === EventSource.CLOSED) {
          teardownEs();
          const wait = retryDelayMs;
          retryDelayMs = Math.min(retryDelayMs * 2, 15_000);
          const scheduleReconnect = () => {
            if (cancelled) return;
            reconnectTimer = window.setTimeout(() => {
              reconnectTimer = null;
              connect();
            }, wait);
          };
          void api
            .getMe()
            .then((me) => {
              if (cancelled) return;
              if (!me.authenticated) {
                expireSession();
                return;
              }
              scheduleReconnect();
            })
            .catch(() => {
              scheduleReconnect();
            });
        }
      };

      listeners = [];
      for (const kind of SSE_EVENT_KINDS) {
        const handler = (ev: Event) => {
          if (cancelled) return;
          const msg = ev as MessageEvent<string>;
          const item = parseSseEvent(kind, typeof msg.data === 'string' ? msg.data : '');
          retryDelayMs = 1000;
          setSseState('live');
          if (kind !== 'heartbeat') {
            setEvents((prev) => [item, ...prev].slice(0, 80));
            if (item.armId) pulseArm(item.armId);
          }
        };
        es.addEventListener(kind, handler);
        listeners.push([kind, handler]);
      }
    };

    connect();

    return () => {
      cancelled = true;
      if (reconnectTimer !== null) window.clearTimeout(reconnectTimer);
      teardownEs();
    };
  }, [user, refreshAll, pulseArm, expireSession]);

  // However the mobile navigation closes (Escape, backdrop, Close button, or choosing an item),
  // the user menu inside it closes too, so it is not found open the next time.
  useEffect(() => {
    if (!mobileNavOpen) setUserMenuOpen(false);
  }, [mobileNavOpen]);

  // Close the user menu on Escape. Dialogs (mobile navigation, drawers, the command palette)
  // close themselves one layer at a time, so this handler does nothing while one is open.
  useEffect(() => {
    if (!userMenuOpen) return undefined;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !hasOpenDialog()) setUserMenuOpen(false);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [userMenuOpen]);

  // Global keyboard shortcuts: Cmd/Ctrl+K and 1-9
  useEffect(() => {
    if (!user) return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPaletteOpen((prev) => !prev);
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey || isTypingTarget(e.target)) return;
      if (document.querySelector('[aria-modal="true"]')) return;
      const found = NAV_ITEMS.find((n) => n.shortcut === e.key);
      if (found) {
        setView(found.id);
        setMobileNavOpen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [user]);

  const handleLogout = async () => {
    try {
      await api.logout();
    } catch {
      // Proceed with clearing client state and reloading even if session already expired.
    } finally {
      setUser(null);
      setArms([]);
      setQuorum(null);
      setEvents([]);
      setSelectedArmId(null);
      setUserMenuOpen(false);
      clearCsrfToken();
      window.location.assign('/');
    }
  };

  const mood: OttiMood = useMemo(() => {
    if (moodOverride) return moodOverride;
    if (status && (status.arms_quarantined > 0 || !status.ledger_balanced)) return 'alert';
    if (quorum && !quorum.can_finalize) return 'alert';
    if (status && status.tasks_total === 0 && status.bft_height === 0) return 'cozy';
    return 'calm';
  }, [moodOverride, status, quorum]);

  const selectedArm = useMemo(
    () => arms.find((a) => a.id === selectedArmId) ?? null,
    [arms, selectedArmId],
  );

  const activeNav = NAV_ITEMS.find((n) => n.id === view) ?? NAV_ITEMS[0];

  if (booting) {
    return (
      <div className="min-h-screen flex items-center justify-center p-6">
        <div className="w-full max-w-sm">
          <LoadingBlock label="Waking Otti and reading node status…" />
        </div>
      </div>
    );
  }

  if (!user) {
    return (
      <>
        <AuthScreen
          status={status}
          statusError={statusError}
          setupRequired={setupRequired}
          theme={theme}
          onToggleTheme={toggleTheme}
          onRetryStatus={() => void bootstrap()}
          onAuthenticated={(authedUser) => {
            setView('fabric');
            setSelectedArmId(null);
            setRouterCap('');
            setEvents([]);
            setArmsError(null);
            setUser(authedUser);
            setSetupRequired(false);
            const wsLabel =
              authedUser.workspace_id === 'ws_default' ? 'Default workspace' : 'Your own workspace';
            notify({
              title: `Welcome, ${authedUser.display_name}`,
              message: `Signed in as ${authedUser.role} · ${wsLabel}`,
              tone: 'good',
            });
          }}
        />
        <ToastHost toasts={toasts} onDismiss={dismissToast} />
      </>
    );
  }

  const renderNav = (isMobile = false) => (
    <div className="flex h-full flex-col justify-between gap-4 p-3">
      <div className="space-y-4">
        <div className="flex items-center justify-between gap-2 px-1 pt-1">
          <button
            type="button"
            onClick={() => {
              setView('fabric');
              if (isMobile) setMobileNavOpen(false);
            }}
            className="flex items-center gap-2.5 min-w-0 text-left"
          >
            <img
              src={ottiMoodSrc(mood)}
              alt="Otti"
              width={36}
              height={36}
              className="h-9 w-9 shrink-0 rounded-full"
            />
            {!collapsed || isMobile ? (
              <div className="min-w-0">
                <div className="font-display text-base font-bold text-ink leading-none">
                  Octop<span className="text-teal">AI</span>
                </div>
                <div className="mt-0.5 text-[10.5px] font-mono text-muted truncate">
                  {status ? `v${status.version} · ` : ''}
                  {mood}
                </div>
              </div>
            ) : null}
          </button>
          {isMobile ? (
            <button
              type="button"
              className="octo-btn octo-btn-ghost octo-btn-sm !p-1.5"
              onClick={() => setMobileNavOpen(false)}
              aria-label="Close navigation"
            >
              <X className="h-4 w-4" />
            </button>
          ) : (
            <button
              type="button"
              className="octo-btn octo-btn-ghost octo-btn-sm !p-1.5 hidden lg:inline-flex"
              onClick={() => setCollapsed((c) => !c)}
              aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}
            >
              {collapsed ? <PanelLeftOpen className="h-4 w-4" /> : <PanelLeftClose className="h-4 w-4" />}
            </button>
          )}
        </div>

        <nav aria-label="Studio workspaces" className="space-y-1">
          {NAV_ITEMS.map((item) => {
            const active = view === item.id;
            return (
              <button
                key={item.id}
                type="button"
                aria-current={active ? 'page' : undefined}
                aria-label={collapsed && !isMobile ? item.label : undefined}
                title={collapsed && !isMobile ? `${item.label} (${item.shortcut})` : undefined}
                onClick={() => {
                  setView(item.id);
                  if (isMobile) setMobileNavOpen(false);
                }}
                className={`flex w-full items-center justify-between gap-2.5 rounded-xl px-2.5 py-2 text-sm font-semibold transition ${
                  active
                    ? 'bg-[var(--coral-soft)] text-ink border border-[color-mix(in_srgb,var(--coral)_32%,transparent)]'
                    : 'text-secondary border border-transparent hover:bg-[var(--bg-subtle)] hover:text-ink'
                }`}
              >
                <span className="flex items-center gap-2.5 min-w-0">
                  <NavIcon name={item.icon} className="h-4 w-4 shrink-0" />
                  {!collapsed || isMobile ? <span className="truncate">{item.label}</span> : null}
                </span>
                {!collapsed || isMobile ? (
                  <kbd className="octo-kbd">{item.shortcut}</kbd>
                ) : null}
              </button>
            );
          })}
        </nav>
      </div>

      <div className="space-y-2 border-t border-[var(--border)] pt-3">
        {!collapsed || isMobile ? (
          <div className="flex items-center justify-between px-1">
            <StatusPill tone={sseState === 'live' ? 'good' : sseState === 'connecting' ? 'info' : 'warn'}>
              <span className={`h-1.5 w-1.5 rounded-full bg-current ${sseState === 'live' ? 'octo-live-dot' : ''}`} />
              {sseState === 'live' ? 'Live' : sseState === 'connecting' ? 'Connecting' : 'Reconnecting'}
            </StatusPill>
            <div className="flex items-center gap-1">
              <a href="/docs/" className="octo-btn octo-btn-ghost octo-btn-sm !px-2" title="Documentation">
                <BookOpen className="h-3.5 w-3.5" />
                Docs
              </a>
              <button
                type="button"
                onClick={toggleTheme}
                className="octo-btn octo-btn-ghost octo-btn-sm !p-1.5"
                aria-label={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
              >
                {theme === 'dark' ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
              </button>
            </div>
          </div>
        ) : (
          <div className="flex flex-col items-center gap-1.5">
            <button
              type="button"
              onClick={toggleTheme}
              className="octo-btn octo-btn-ghost octo-btn-sm !p-1.5"
              aria-label={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
            >
              {theme === 'dark' ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
            </button>
            <a href="/docs/" className="octo-btn octo-btn-ghost octo-btn-sm !p-1.5" aria-label="Docs">
              <BookOpen className="h-4 w-4" />
            </a>
          </div>
        )}

        <div className="relative">
          <button
            type="button"
            onClick={() => setUserMenuOpen((o) => !o)}
            className="flex w-full items-center gap-2.5 rounded-xl bg-[var(--bg-inset)] border border-[var(--border)] px-2.5 py-2 text-left hover:border-[var(--border-strong)]"
            aria-expanded={userMenuOpen}
            aria-label="User menu"
          >
            <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[var(--teal-soft)] text-xs font-bold text-teal">
              {(user.display_name || user.username).slice(0, 2).toUpperCase()}
            </span>
            {!collapsed || isMobile ? (
              <div className="min-w-0 flex-1">
                <div className="text-xs font-bold text-ink truncate">{user.display_name}</div>
                <div className="text-[10.5px] text-muted truncate">{user.role}</div>
              </div>
            ) : null}
          </button>
          {userMenuOpen ? (
            <div className="octo-float absolute bottom-full left-0 mb-2 w-52 p-2 z-30 space-y-1 text-xs">
              <div className="px-2.5 py-1.5 border-b border-[var(--border)]">
                <div className="font-bold text-ink truncate">@{user.username}</div>
                <div className="font-mono text-[10.5px] text-muted truncate">{user.wallet_id}</div>
              </div>
              <button
                type="button"
                className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-secondary hover:bg-[var(--bg-subtle)]"
                onClick={() => {
                  setView('settings');
                  setUserMenuOpen(false);
                  if (isMobile) setMobileNavOpen(false);
                }}
              >
                Account & settings
              </button>
              <button
                type="button"
                className="flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[var(--rose)] hover:bg-[var(--rose-soft)]"
                onClick={() => void handleLogout()}
              >
                <LogOut className="h-3.5 w-3.5" />
                Sign out
              </button>
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );

  return (
    <div className="min-h-screen flex">
      <a
        href="#main-content"
        className="sr-only focus:not-sr-only focus:fixed focus:left-3 focus:top-3 focus:z-[60] octo-btn octo-btn-primary octo-btn-sm"
        onClick={(e) => {
          e.preventDefault();
          document.getElementById('main-content')?.focus();
        }}
      >
        Skip to main content
      </a>
      {/* Desktop sidebar */}
      <aside
        className={`hidden lg:block sticky top-0 h-screen shrink-0 border-r border-[var(--border)] octo-glass transition-[width] duration-200 ${
          collapsed ? 'w-[72px]' : 'w-60'
        }`}
      >
        {renderNav(false)}
      </aside>

      {/* Mobile sidebar */}
      {mobileNavOpen ? (
        <MobileNavOverlay onClose={() => setMobileNavOpen(false)}>{renderNav(true)}</MobileNavOverlay>
      ) : null}

      {/* Main content */}
      <div className="flex-1 min-w-0 flex flex-col">
        <header className="sticky top-0 z-20 flex flex-wrap items-center justify-between gap-3 border-b border-[var(--border)] octo-glass px-4 py-3 sm:px-6">
          <div className="flex items-center gap-3 min-w-0">
            <button
              type="button"
              className="octo-btn octo-btn-ghost octo-btn-sm octo-mobile-only p-1.5 lg:hidden"
              onClick={() => setMobileNavOpen(true)}
              aria-label="Open navigation"
            >
              <Menu className="h-5 w-5" />
            </button>
            <div className="min-w-0">
              <h1 className="font-display text-lg font-bold text-ink leading-tight truncate">
                {activeNav.label}
              </h1>
              <p className="text-xs text-muted truncate hidden sm:block">{activeNav.subtitle}</p>
            </div>
          </div>

          <div className="flex items-center gap-2">
            {status ? (
              <div className="hidden md:flex items-center gap-1.5 text-xs font-mono">
                <StatusPill tone="neutral">{status.node_id}</StatusPill>
                <StatusPill tone="indigo">BFT #{status.bft_height}</StatusPill>
                <StatusPill tone={status.ledger_balanced ? 'good' : 'bad'}>
                  {status.ledger_balanced ? 'Balanced' : 'Imbalanced'}
                </StatusPill>
              </div>
            ) : null}
            <button
              type="button"
              onClick={() => setPaletteOpen(true)}
              className="octo-btn octo-btn-sm"
              aria-label="Open command palette"
            >
              <Search className="h-3.5 w-3.5" />
              <span className="hidden sm:inline text-muted">Jump</span>
              <kbd className="octo-kbd hidden sm:inline-flex">⌘K</kbd>
            </button>
            <button
              type="button"
              onClick={() => setActivityOpen(true)}
              className="octo-btn octo-btn-sm"
              aria-label="Toggle live activity drawer"
            >
              <Activity className="h-3.5 w-3.5 text-teal" />
              <span className="font-mono tabular">{events.length}</span>
            </button>
            {view !== 'router' ? (
              <button
                type="button"
                onClick={() => setView('router')}
                className="octo-btn octo-btn-primary octo-btn-sm"
              >
                <Send className="h-3.5 w-3.5" />
                Route Task
              </button>
            ) : null}
          </div>
        </header>

        <main
          id="main-content"
          tabIndex={-1}
          className="flex-1 p-4 sm:p-6 max-w-[1440px] w-full mx-auto focus:outline-none"
        >
          {view === 'fabric' ? (
            <FabricView
              status={status}
              arms={arms}
              quorum={quorum}
              armsError={armsError}
              mood={mood}
              activeArmIds={activeArmIds}
              selectedArmId={selectedArmId}
              events={events}
              sseState={sseState}
              userRole={user.role}
              onSelectArm={(arm) => setSelectedArmId(arm.id)}
              onPulseArm={pulseArm}
              onRefreshAll={refreshAll}
              onNavigate={setView}
              onMoodFlash={flashMood}
              notify={notify}
            />
          ) : null}
          {view === 'router' ? (
            <RouterView
              userRole={user.role}
              workspaceId={user.workspace_id}
              initialCapability={routerCap}
              onPulseArm={pulseArm}
              onMoodFlash={flashMood}
              onRefreshStatus={refreshAll}
              notify={notify}
            />
          ) : null}
          {view === 'consensus' ? (
            <ConsensusView
              arms={arms}
              userRole={user.role}
              onSelectArm={(arm) => setSelectedArmId(arm.id)}
              onRefreshAll={refreshAll}
              onMoodFlash={flashMood}
              notify={notify}
            />
          ) : null}
          {view === 'codecs' ? <CodecsView userRole={user.role} notify={notify} /> : null}
          {view === 'memory' ? (
            <MemoryView userRole={user.role} onRefreshStatus={refreshStatus} notify={notify} />
          ) : null}
          {view === 'sandbox' ? (
            <SandboxView userRole={user.role} onRefreshStatus={refreshStatus} notify={notify} />
          ) : null}
          {view === 'exchange' ? (
            <ExchangeView user={user} arms={arms} onRefreshStatus={refreshAll} notify={notify} />
          ) : null}
          {view === 'protocols' ? <ProtocolsView userRole={user.role} notify={notify} /> : null}
          {view === 'settings' ? (
            <SettingsView user={user} status={status} onRefreshAll={refreshAll} notify={notify} />
          ) : null}
        </main>
      </div>

      {/* Arm inspector */}
      <ArmInspectorDrawer
        arm={selectedArm}
        userRole={user.role}
        onClose={() => setSelectedArmId(null)}
        onUpdated={refreshAll}
        onRouteWithCapability={(cap) => {
          setRouterCap(cap);
          setView('router');
        }}
        notify={notify}
      />

      {/* Live activity drawer */}
      <Drawer
        open={activityOpen}
        title="Live activity"
        subtitle="Real-time SSE events received in this session"
        onClose={() => setActivityOpen(false)}
      >
        {events.length === 0 ? (
          <EmptyState
            compact
            mood="cozy"
            title="No events recorded yet"
            description="Events from tasks, BFT rounds, ledger settlements, and mesh topics appear here."
          />
        ) : (
          <ul className="space-y-2 text-xs">
            {events.map((ev) => (
              <li key={ev.uid} className="octo-inset p-3 space-y-1">
                <div className="flex items-center justify-between">
                  <StatusPill tone="info">{ev.kind}</StatusPill>
                  <span className="font-mono text-muted">{formatTime(ev.receivedAt)}</span>
                </div>
                <p className="text-ink break-words">{ev.summary}</p>
              </li>
            ))}
          </ul>
        )}
      </Drawer>

      {/* Command palette */}
      <CommandPalette
        open={paletteOpen}
        theme={theme}
        onClose={() => setPaletteOpen(false)}
        onSelectView={setView}
        onToggleTheme={toggleTheme}
        onRefresh={() => void refreshAll()}
      />

      <ToastHost toasts={toasts} onDismiss={dismissToast} />
    </div>
  );
}
