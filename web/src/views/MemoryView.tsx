// OctopAI v2.0.0 — 3-Tier OS-Paged Cognitive Memory View
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { Archive, Database, Layers, Plus, Search, Trash2 } from 'lucide-react';
import { ConfirmModal } from '../components/Modal';
import {
  EmptyState,
  ErrorBanner,
  LoadingBlock,
  StatusPill,
} from '../components/Primitives';
import type { NotifyFn } from '../components/ToastHost';
import { api, errorMessage } from '../lib/api';
import {
  clampPct,
  formatBytes,
  formatDateTime,
  formatUs,
  hasRole,
  pluralize,
} from '../lib/format';
import type {
  MemoryItem,
  MemorySearchResponse,
  MemoryStats,
  MemoryTier,
  UserRole,
} from '../lib/types';

interface MemoryViewProps {
  userRole: UserRole;
  onRefreshStatus: () => Promise<void> | void;
  notify: NotifyFn;
}

const TIERS: ReadonlyArray<{ id: MemoryTier; label: string; tone: 'coral' | 'info' | 'indigo' }> = [
  { id: 'working', label: 'Working', tone: 'coral' },
  { id: 'semantic', label: 'Semantic', tone: 'info' },
  { id: 'archival', label: 'Archival', tone: 'indigo' },
];

export function MemoryView({ userRole, onRefreshStatus, notify }: MemoryViewProps) {
  const [items, setItems] = useState<MemoryItem[]>([]);
  const [stats, setStats] = useState<MemoryStats | null>(null);
  const [loading, setLoading] = useState(true);
  const [errMsg, setErrMsg] = useState<string | null>(null);

  // Add form
  const [title, setTitle] = useState('');
  const [content, setContent] = useState('');
  const [tier, setTier] = useState<MemoryTier>('working');
  const [tagsRaw, setTagsRaw] = useState('');
  const [salience, setSalience] = useState(0.75);
  const [saving, setSaving] = useState(false);

  // Search
  const [query, setQuery] = useState('');
  const [useBinary, setUseBinary] = useState(true);
  const [filterTiers, setFilterTiers] = useState<MemoryTier[]>(['working', 'semantic', 'archival']);
  const [searchRes, setSearchRes] = useState<MemorySearchResponse | null>(null);
  const [searching, setSearching] = useState(false);
  const searchSeqRef = useRef(0);

  // Delete modal
  const [pendingDelete, setPendingDelete] = useState<MemoryItem | null>(null);
  const [deleting, setDeleting] = useState(false);

  const canWrite = hasRole(userRole, 'agent');
  const canDelete = hasRole(userRole, 'operator');

  const load = useCallback(async () => {
    try {
      const res = await api.listMemory();
      setItems(res.items ?? []);
      setStats(res.stats ?? null);
      setErrMsg(null);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const handleCreate = async (e: FormEvent) => {
    e.preventDefault();
    if (!title.trim() || !content.trim()) {
      setErrMsg('Title and content are required.');
      return;
    }
    setErrMsg(null);
    setSaving(true);
    try {
      const tags = tagsRaw
        .split(',')
        .map((t) => t.trim())
        .filter(Boolean);
      const res = await api.createMemory({
        title: title.trim(),
        content: content.trim(),
        tier,
        tags,
        salience,
      });
      setTitle('');
      setContent('');
      setTagsRaw('');
      const evicted = res.evicted_to_semantic?.length ?? 0;
      notify({
        title: `Stored in ${res.item.tier} memory`,
        message:
          evicted > 0
            ? `Auto-paged ${pluralize(evicted, 'older item')} to semantic tier.`
            : res.item.title,
        tone: 'good',
        sticker: 'memory',
      });
      await Promise.all([load(), Promise.resolve(onRefreshStatus())]);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setSaving(false);
    }
  };

  const handleSearch = async (e: FormEvent) => {
    e.preventDefault();
    if (!query.trim()) {
      searchSeqRef.current += 1;
      setSearchRes(null);
      return;
    }
    const seq = ++searchSeqRef.current;
    setSearching(true);
    setErrMsg(null);
    try {
      const res = await api.searchMemory({
        query: query.trim(),
        top_k: 12,
        tiers: filterTiers,
        use_binary_prefilter: useBinary,
      });
      // Ignore a reply for a search the user has since cleared or replaced.
      if (seq === searchSeqRef.current) setSearchRes(res);
    } catch (err) {
      if (seq === searchSeqRef.current) setErrMsg(errorMessage(err));
    } finally {
      setSearching(false);
    }
  };

  const handlePage = async (item: MemoryItem, target: MemoryTier) => {
    try {
      await api.pageMemory(item.id, target);
      notify({
        title: `Paged to ${target}`,
        message: item.title,
        tone: 'info',
        sticker: 'memory',
      });
      await load();
    } catch (err) {
      notify({ title: 'Could not page memory', message: errorMessage(err), tone: 'bad' });
    }
  };

  const handleDeleteConfirmed = async () => {
    if (!pendingDelete) return;
    setDeleting(true);
    try {
      await api.deleteMemory(pendingDelete.id);
      notify({ title: 'Memory deleted', message: pendingDelete.title, tone: 'neutral' });
      setPendingDelete(null);
      setSearchRes((prev) =>
        prev ? { ...prev, results: prev.results.filter((r) => r.item.id !== pendingDelete.id) } : null,
      );
      await Promise.all([load(), Promise.resolve(onRefreshStatus())]);
    } catch (err) {
      notify({ title: 'Delete failed', message: errorMessage(err), tone: 'bad' });
    } finally {
      setDeleting(false);
    }
  };

  const toggleTier = (t: MemoryTier) => {
    setFilterTiers((prev) =>
      prev.includes(t) ? (prev.length > 1 ? prev.filter((x) => x !== t) : prev) : [...prev, t],
    );
  };

  if (loading && !stats) {
    return <LoadingBlock label="Loading three-tier memory…" />;
  }

  const budgetUsedPct =
    stats && stats.working_budget_tokens > 0
      ? clampPct((stats.working_tokens / stats.working_budget_tokens) * 100)
      : 0;

  return (
    <div className="space-y-5 octo-view-enter">
      {errMsg ? <ErrorBanner message={errMsg} onRetry={() => void load()} /> : null}

      {/* 3-tier stacked/visual cards */}
      <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
        <div className="octo-card p-4 space-y-2.5 border-t-2 border-t-[var(--coral)]">
          <div className="flex items-center justify-between">
            <span className="inline-flex items-center gap-2 text-sm font-bold text-ink">
              <Layers className="h-4 w-4 text-coral" />
              Working context
            </span>
            <StatusPill tone="coral">{pluralize(stats?.working_count ?? 0, 'item')}</StatusPill>
          </div>
          <p className="text-xs text-muted">
            Hot, active context window. Overflows automatically evict to semantic memory.
          </p>
          <div className="octo-meter">
            <div
              className="octo-meter-fill"
              style={{
                width: `${budgetUsedPct}%`,
                backgroundColor: budgetUsedPct > 85 ? 'var(--amber)' : 'var(--coral)',
              }}
            />
          </div>
          <div className="flex justify-between text-[11px] font-mono text-muted tabular">
            <span>
              {stats?.working_tokens ?? 0} / {stats?.working_budget_tokens ?? 0} tokens
            </span>
            <span>{budgetUsedPct.toFixed(0)}%</span>
          </div>
        </div>

        <div className="octo-card p-4 space-y-2.5 border-t-2 border-t-[var(--teal)]">
          <div className="flex items-center justify-between">
            <span className="inline-flex items-center gap-2 text-sm font-bold text-ink">
              <Database className="h-4 w-4 text-teal" />
              Semantic memory
            </span>
            <StatusPill tone="info">{pluralize(stats?.semantic_count ?? 0, 'item')}</StatusPill>
          </div>
          <p className="text-xs text-muted">
            Indexed with a 1-bit binary Hamming prefilter and 256-d cosine rerank.
          </p>
          <div className="pt-1 flex items-center justify-between text-xs">
            <span className="text-muted">Qdrant registry</span>
            <StatusPill tone={stats?.qdrant_bridge === 'configured' ? 'info' : 'neutral'}>
              {stats?.qdrant_bridge === 'configured' ? 'Registered (sync planned)' : 'Not configured'}
            </StatusPill>
          </div>
        </div>

        <div className="octo-card p-4 space-y-2.5 border-t-2 border-t-[var(--indigo)]">
          <div className="flex items-center justify-between">
            <span className="inline-flex items-center gap-2 text-sm font-bold text-ink">
              <Archive className="h-4 w-4 text-[var(--indigo)]" />
              Archival storage
            </span>
            <StatusPill tone="indigo">{pluralize(stats?.archival_count ?? 0, 'item')}</StatusPill>
          </div>
          <p className="text-xs text-muted">
            Cold memories paged out as TOON + LZ4 compressed bytes on local disk.
          </p>
          <div className="pt-1 flex items-center justify-between text-xs">
            <span className="text-muted">Bytes saved</span>
            <span className="font-mono font-bold text-ink tabular">
              {formatBytes(stats?.archival_saved_bytes ?? 0)}
            </span>
          </div>
        </div>
      </div>

      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Add memory form */}
        <form onSubmit={handleCreate} className="octo-card p-5 xl:col-span-5 space-y-3.5">
          <h2 className="text-base font-bold text-ink">Store a memory</h2>
          <div>
            <label htmlFor="mem-title" className="octo-label">
              Title
            </label>
            <input
              id="mem-title"
              className="octo-input"
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder="e.g. Quorum policy for edge nodes"
            />
          </div>
          <div>
            <label htmlFor="mem-content" className="octo-label">
              Content
            </label>
            <textarea
              id="mem-content"
              className="octo-textarea"
              rows={4}
              value={content}
              onChange={(e) => setContent(e.target.value)}
              placeholder="Write the note, fact, or decision to index…"
            />
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div>
              <label htmlFor="mem-tier" className="octo-label">
                Initial tier
              </label>
              <select
                id="mem-tier"
                className="octo-select"
                value={tier}
                onChange={(e) => setTier(e.target.value as MemoryTier)}
              >
                <option value="working">Working</option>
                <option value="semantic">Semantic</option>
                <option value="archival">Archival</option>
              </select>
            </div>
            <div>
              <label htmlFor="mem-salience" className="octo-label">
                Salience ({salience.toFixed(2)})
              </label>
              <input
                id="mem-salience"
                type="range"
                min={0}
                max={1}
                step={0.05}
                value={salience}
                onChange={(e) => setSalience(Number(e.target.value))}
                className="octo-range mt-2"
              />
            </div>
          </div>
          <div>
            <label htmlFor="mem-tags" className="octo-label">
              Tags (comma-separated)
            </label>
            <input
              id="mem-tags"
              className="octo-input"
              value={tagsRaw}
              onChange={(e) => setTagsRaw(e.target.value)}
              placeholder="bft, policy, edge"
            />
          </div>
          <button
            type="submit"
            className="octo-btn octo-btn-primary w-full"
            disabled={!canWrite || saving}
          >
            <Plus className="h-4 w-4" />
            {saving ? 'Saving…' : 'Save Memory'}
          </button>
          {!canWrite ? (
            <p className="text-[11px] text-muted">Requires agent, operator, or admin role.</p>
          ) : null}
        </form>

        {/* Hybrid search + list */}
        <section className="octo-card p-5 xl:col-span-7 space-y-4">
          <h2 className="sr-only">Search and stored memories</h2>
          <form onSubmit={handleSearch} className="space-y-2.5">
            <div className="flex gap-2">
              <div className="relative flex-1">
                <Search className="h-4 w-4 text-muted absolute left-3 top-1/2 -translate-y-1/2" />
                <input
                  type="search"
                  className="octo-input !pl-9"
                  value={query}
                  onChange={(e) => {
                    setQuery(e.target.value);
                    if (!e.target.value.trim()) {
                      searchSeqRef.current += 1;
                      setSearchRes(null);
                    }
                  }}
                  placeholder="Hybrid recall across cosine, lexical, and Hamming…"
                  aria-label="Search memories"
                />
              </div>
              <button type="submit" className="octo-btn octo-btn-teal" disabled={searching}>
                {searching ? 'Searching…' : 'Search'}
              </button>
            </div>
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
              <div className="flex flex-wrap items-center gap-1.5">
                {TIERS.map((t) => {
                  const active = filterTiers.includes(t.id);
                  return (
                    <button
                      key={t.id}
                      type="button"
                      aria-pressed={active}
                      onClick={() => toggleTier(t.id)}
                      className={`octo-pill ${active ? `tone-${t.tone}` : ''}`}
                    >
                      {t.label}
                    </button>
                  );
                })}
              </div>
              <label className="inline-flex items-center gap-1.5 cursor-pointer text-secondary">
                <input
                  type="checkbox"
                  checked={useBinary}
                  onChange={(e) => setUseBinary(e.target.checked)}
                  className="accent-[var(--teal)]"
                />
                1-bit binary prefilter
              </label>
            </div>
          </form>

          {searchRes ? (
            <div className="space-y-2.5">
              <div className="flex items-center justify-between text-xs text-muted">
                <span>
                  {pluralize(searchRes.results.length, 'hit')} · scanned{' '}
                  {searchRes.candidates_scanned} in {formatUs(searchRes.elapsed_us)}
                </span>
                <button
                  type="button"
                  className="octo-btn octo-btn-ghost octo-btn-sm"
                  onClick={() => {
                  searchSeqRef.current += 1;
                  setSearchRes(null);
                }}
                >
                  Show all
                </button>
              </div>
              {searchRes.results.length === 0 ? (
                <EmptyState
                  compact
                  sticker="memory"
                  title="No matching memories"
                  description="Try broader wording or enable all three tiers."
                />
              ) : (
                searchRes.results.map((hit) => (
                  <div key={hit.item.id} className="octo-panel p-3.5 space-y-2 text-xs">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="font-bold text-sm text-ink">{hit.item.title}</span>
                      <div className="flex items-center gap-1.5 font-mono">
                        <StatusPill tone={hit.score >= 0.7 ? 'good' : hit.score >= 0.4 ? 'info' : 'neutral'}>
                          score {hit.score.toFixed(3)}
                        </StatusPill>
                        <StatusPill tone="neutral">{hit.item.tier}</StatusPill>
                      </div>
                    </div>
                    <p className="text-secondary leading-relaxed">{hit.item.content}</p>
                    <div className="flex flex-wrap gap-3 font-mono text-[11px] text-muted">
                      <span>cos {hit.cosine.toFixed(3)}</span>
                      <span>lex {hit.lexical.toFixed(3)}</span>
                      <span>hamming {hit.hamming_similarity.toFixed(3)}</span>
                    </div>
                  </div>
                ))
              )}
            </div>
          ) : items.length === 0 ? (
            <EmptyState
              sticker="memory"
              title="No memories stored yet"
              description="Save a note on the left to test live working-context budgets, TOON archival paging, and hybrid recall."
            />
          ) : (() => {
            const visibleItems = items.filter((it) => filterTiers.includes(it.tier));
            if (visibleItems.length === 0) {
              return (
                <EmptyState
                  compact
                  sticker="memory"
                  title="No memories in selected tiers"
                  description="Enable additional tiers above to view stored memories."
                />
              );
            }
            return (
              <div className="space-y-2.5 max-h-[520px] overflow-y-auto pr-1">
                {visibleItems.map((item) => {
                  const tierMeta = TIERS.find((t) => t.id === item.tier) ?? TIERS[1];
                  const uniqueTags = Array.from(new Set(item.tags));
                  return (
                    <article key={item.id} className="octo-inset p-3.5 space-y-2 text-xs">
                      <div className="flex flex-wrap items-start justify-between gap-2">
                        <div>
                          <h3 className="text-sm font-bold text-ink">{item.title}</h3>
                          <span className="text-[11px] text-muted">
                            {formatDateTime(item.created_at)} · salience {item.salience.toFixed(2)}
                            {typeof (item.token_count ?? item.est_tokens ?? item.tokens) === 'number'
                              ? ` · ${pluralize(item.token_count ?? item.est_tokens ?? item.tokens ?? 0, 'token')}`
                              : ''}
                          </span>
                        </div>
                        <StatusPill tone={tierMeta.tone}>{tierMeta.label}</StatusPill>
                      </div>
                      <p className="text-secondary leading-relaxed whitespace-pre-wrap">
                        {item.content}
                      </p>
                      {uniqueTags.length > 0 ? (
                        <div className="flex flex-wrap gap-1">
                          {uniqueTags.map((tag) => (
                            <span key={tag} className="octo-pill text-[10px]">
                              #{tag}
                            </span>
                          ))}
                        </div>
                      ) : null}
                      <div className="flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-[var(--border)]">
                        <div className="flex flex-wrap gap-1.5">
                          {TIERS.filter((t) => t.id !== item.tier).map((t) => (
                            <button
                              key={t.id}
                              type="button"
                              disabled={!canWrite}
                              onClick={() => void handlePage(item, t.id)}
                              className="octo-btn octo-btn-sm"
                            >
                              Page to {t.label}
                            </button>
                          ))}
                        </div>
                        {canDelete ? (
                          <button
                            type="button"
                            onClick={() => setPendingDelete(item)}
                            className="octo-btn octo-btn-danger octo-btn-sm"
                            aria-label={`Delete ${item.title}`}
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                            Delete
                          </button>
                        ) : null}
                      </div>
                    </article>
                  );
                })}
              </div>
            );
          })()}
        </section>
      </div>

      <ConfirmModal
        open={Boolean(pendingDelete)}
        title="Delete memory?"
        description={
          pendingDelete
            ? `Permanently remove "${pendingDelete.title}" from ${pendingDelete.tier} memory?`
            : ''
        }
        confirmLabel="Delete memory"
        danger
        busy={deleting}
        onConfirm={() => void handleDeleteConfirmed()}
        onCancel={() => setPendingDelete(null)}
      />
    </div>
  );
}
