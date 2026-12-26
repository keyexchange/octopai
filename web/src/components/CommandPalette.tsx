// OctopAI v2.0.0 — Cmd/Ctrl+K Quick Command Palette
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useEffect, useMemo, useRef, useState } from 'react';
import { ArrowRight, BookOpen, Moon, RefreshCw, Search, Sun } from 'lucide-react';
import { useDialogFocusTrap } from './Modal';
import { NavIcon } from './Primitives';
import { NAV_ITEMS, type NavIconName } from '../lib/presets';
import type { ThemeMode } from '../lib/theme';
import type { ViewId } from '../lib/types';

interface CommandPaletteProps {
  open: boolean;
  theme: ThemeMode;
  onClose: () => void;
  onSelectView: (view: ViewId) => void;
  onToggleTheme: () => void;
  onRefresh: () => void;
}

interface PaletteEntry {
  id: string;
  label: string;
  hint: string;
  badge?: string;
  icon?: NavIconName;
  kind: 'view' | 'theme' | 'refresh' | 'docs';
  run: () => void;
}

export function CommandPalette({
  open,
  theme,
  onClose,
  onSelectView,
  onToggleTheme,
  onRefresh,
}: CommandPaletteProps) {
  const [query, setQuery] = useState('');
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const dialogRef = useRef<HTMLDivElement | null>(null);

  useDialogFocusTrap(open, dialogRef, onClose, false);

  useEffect(() => {
    if (open) {
      setQuery('');
      setActiveIdx(0);
      const timer = window.setTimeout(() => inputRef.current?.focus(), 10);
      return () => window.clearTimeout(timer);
    }
    return undefined;
  }, [open]);

  const entries = useMemo<PaletteEntry[]>(() => {
    const navEntries: PaletteEntry[] = NAV_ITEMS.map((item) => ({
      id: `nav-${item.id}`,
      label: `Go to ${item.label}`,
      hint: item.subtitle,
      badge: item.shortcut,
      icon: item.icon,
      kind: 'view',
      run: () => {
        onSelectView(item.id);
        onClose();
      },
    }));
    const actions: PaletteEntry[] = [
      {
        id: 'act-theme',
        label: theme === 'dark' ? 'Switch to Alabaster Reef (light)' : 'Switch to Pelagic Twilight (dark)',
        hint: 'Toggle Studio color theme',
        kind: 'theme',
        run: () => {
          onToggleTheme();
          onClose();
        },
      },
      {
        id: 'act-refresh',
        label: 'Refresh live node status',
        hint: 'Re-fetch status and arm topology from this node',
        kind: 'refresh',
        run: () => {
          onRefresh();
          onClose();
        },
      },
      {
        id: 'act-docs',
        label: 'Open interactive documentation',
        hint: 'Opens /docs/ in this node',
        kind: 'docs',
        run: () => {
          onClose();
          window.location.assign('/docs/');
        },
      },
    ];
    return [...navEntries, ...actions];
  }, [onClose, onRefresh, onSelectView, onToggleTheme, theme]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return entries;
    return entries.filter(
      (e) => e.label.toLowerCase().includes(q) || e.hint.toLowerCase().includes(q),
    );
  }, [entries, query]);

  if (!open) return null;

  const safeIdx = Math.min(activeIdx, Math.max(0, filtered.length - 1));
  const activeOptionId = filtered[safeIdx] ? `palette-opt-${filtered[safeIdx].id}` : undefined;

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/55 backdrop-blur-xs px-4 pt-[12vh]"
      role="presentation"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-label="Quick command palette"
        tabIndex={-1}
        className="octo-float octo-modal-enter w-full max-w-lg overflow-hidden"
        onKeyDown={(e) => {
          const moveTo = (idx: number) => {
            setActiveIdx(idx);
            const el = filtered[idx]
              ? document.getElementById(`palette-opt-${filtered[idx].id}`)
              : null;
            if (el && typeof el.scrollIntoView === 'function') {
              el.scrollIntoView({ block: 'nearest' });
            }
          };
          if (e.key === 'ArrowDown') {
            e.preventDefault();
            moveTo(filtered.length ? (safeIdx + 1) % filtered.length : 0);
          } else if (e.key === 'ArrowUp') {
            e.preventDefault();
            moveTo(filtered.length ? (safeIdx - 1 + filtered.length) % filtered.length : 0);
          } else if (e.key === 'Enter' && filtered[safeIdx]) {
            e.preventDefault();
            filtered[safeIdx].run();
          }
        }}
      >
        <div className="flex items-center gap-2.5 border-b border-[var(--border)] px-4 py-3">
          <Search className="h-4 w-4 text-muted shrink-0" />
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIdx(0);
            }}
            placeholder="Jump to a workspace or run an action…"
            aria-label="Search commands"
            role="combobox"
            aria-expanded={filtered.length > 0}
            aria-controls={filtered.length > 0 ? 'palette-listbox' : undefined}
            aria-autocomplete="list"
            aria-activedescendant={activeOptionId}
            autoComplete="off"
            className="w-full bg-transparent text-sm text-ink placeholder:text-muted focus:outline-none"
          />
          <kbd className="octo-kbd">Esc</kbd>
        </div>
        <div className="max-h-80 overflow-y-auto p-2">
          {filtered.length === 0 ? (
            <p role="status" className="px-3 py-6 text-center text-xs text-muted">
              No matching workspaces or actions.
            </p>
          ) : null}
          {filtered.length > 0 ? (
            <div id="palette-listbox" role="listbox" aria-label="Commands">
              {filtered.map((entry, idx) => {
                const selected = idx === safeIdx;
                return (
                  <button
                    key={entry.id}
                    id={`palette-opt-${entry.id}`}
                    type="button"
                    role="option"
                    aria-selected={selected}
                    tabIndex={-1}
                    onMouseEnter={() => setActiveIdx(idx)}
                    onClick={entry.run}
                    className={`flex w-full items-center justify-between gap-3 rounded-xl px-3 py-2.5 text-left transition-colors ${
                      selected ? 'bg-[var(--teal-soft)] text-ink' : 'text-secondary hover:bg-[var(--bg-subtle)]'
                    }`}
                  >
                    <div className="flex items-center gap-3 min-w-0">
                      <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[var(--bg-subtle)] text-sm">
                        {entry.kind === 'theme' ? (
                          theme === 'dark' ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />
                        ) : entry.kind === 'refresh' ? (
                          <RefreshCw className="h-4 w-4" />
                        ) : entry.kind === 'docs' ? (
                          <BookOpen className="h-4 w-4" />
                        ) : entry.icon ? (
                          <NavIcon name={entry.icon} className="h-4 w-4" />
                        ) : null}
                      </span>
                      <div className="min-w-0">
                        <div className="text-sm font-semibold text-ink truncate">{entry.label}</div>
                        <div className="text-xs text-muted truncate">{entry.hint}</div>
                      </div>
                    </div>
                    {entry.badge ? (
                      <kbd className="octo-kbd shrink-0">{entry.badge}</kbd>
                    ) : (
                      <ArrowRight className="h-3.5 w-3.5 text-muted shrink-0" />
                    )}
                  </button>
                );
              })}
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
}
