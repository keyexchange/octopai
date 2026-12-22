// OctopAI v1.1.0 — TOON & Graphlink v2 Codecs Workbench
// Author: Prof Ash (ash@keyexchange.org) — Apache-2.0

import { useCallback, useEffect, useState } from 'react';
import { ArrowLeftRight, Minimize2, Sparkles } from 'lucide-react';
import {
  CopyButton,
  EmptyState,
  ErrorBanner,
  StatusPill,
} from '../components/Primitives';
import type { NotifyFn } from '../components/ToastHost';
import { api, errorMessage } from '../lib/api';
import {
  clampPct,
  deltaTone,
  formatBytes,
  formatPct,
  formatUs,
  hasRole,
  parseNumberVector,
  shortHash,
} from '../lib/format';
import {
  CONTEXT_DELTA_EXAMPLE,
  GRAPHLINK_MODES,
  makeExampleVectorPair,
  TOON_EXAMPLE_INPUTS,
} from '../lib/presets';
import type {
  CodecHistoryItem,
  ContextDeltaResponse,
  GraphlinkCompressResponse,
  GraphlinkMode,
  ToonEncodeResponse,
  UserRole,
} from '../lib/types';

interface CodecsViewProps {
  userRole: UserRole;
  notify: NotifyFn;
}

export function CodecsView({ userRole, notify }: CodecsViewProps) {
  const canOperate = hasRole(userRole, 'operator');
  const [tab, setTab] = useState<'toon' | 'graphlink'>('toon');
  const [glSub, setGlSub] = useState<'context' | 'vector'>('context');
  const [errMsg, setErrMsg] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // TOON state
  const [jsonInput, setJsonInput] = useState(TOON_EXAMPLE_INPUTS[0].json);
  const [toonText, setToonText] = useState('');
  const [toonStats, setToonStats] = useState<ToonEncodeResponse | null>(null);
  const [decodeUs, setDecodeUs] = useState<number | null>(null);

  // Graphlink context delta state
  const [prevText, setPrevText] = useState(CONTEXT_DELTA_EXAMPLE.previous);
  const [currText, setCurrText] = useState(CONTEXT_DELTA_EXAMPLE.current);
  const [ctxRes, setCtxRes] = useState<ContextDeltaResponse | null>(null);

  // Graphlink vector delta state
  const [initialPair] = useState(() => makeExampleVectorPair(64));
  const [baseVec, setBaseVec] = useState(initialPair.baseline);
  const [currVec, setCurrVec] = useState(initialPair.current);
  const [epsilon, setEpsilon] = useState(0.01);
  const [mode, setMode] = useState<GraphlinkMode>('i8');
  const [vecRes, setVecRes] = useState<GraphlinkCompressResponse | null>(null);

  const [history, setHistory] = useState<CodecHistoryItem[]>([]);
  const [historyErr, setHistoryErr] = useState<string | null>(null);

  const loadHistory = useCallback(async () => {
    try {
      const items = await api.getCodecHistory();
      setHistory(items);
      setHistoryErr(null);
    } catch (err) {
      setHistoryErr(errorMessage(err, 'Could not load compression history.'));
    }
  }, []);

  useEffect(() => {
    void loadHistory();
  }, [loadHistory]);

  const handleEncodeToon = async () => {
    setErrMsg(null);
    let parsed: unknown;
    try {
      parsed = JSON.parse(jsonInput);
    } catch {
      setErrMsg('Input is not valid JSON.');
      return;
    }
    setBusy(true);
    try {
      const res = await api.encodeToon(parsed);
      setToonText(res.toon);
      setToonStats(res);
      setDecodeUs(null);
      notify({
        title: 'Encoded to TOON',
        message: `${formatPct(res.bytes_saved_pct)} bytes saved · ${formatUs(res.elapsed_us)}`,
        tone: res.bytes_saved_pct >= 0 ? 'good' : 'warn',
        sticker: 'compressed',
      });
      await loadHistory();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDecodeToon = async () => {
    setErrMsg(null);
    if (!toonText.trim()) {
      setErrMsg('Enter TOON text to decode back into JSON.');
      return;
    }
    setBusy(true);
    try {
      const res = await api.decodeToon(toonText);
      setJsonInput(JSON.stringify(res.data, null, 2));
      setDecodeUs(res.elapsed_us);
      notify({
        title: 'Decoded TOON to JSON',
        message: `Completed in ${formatUs(res.elapsed_us)}`,
        tone: 'info',
        sticker: 'compressed',
      });
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const handleContextDelta = async () => {
    setErrMsg(null);
    setBusy(true);
    try {
      const res = await api.contextDelta({
        previous_text: prevText,
        current_text: currText,
        epsilon,
        mode,
      });
      setCtxRes(res);
      notify({
        title: 'Context delta computed',
        message: `Text saved ${formatPct(res.text_saved_pct)} · drift ${res.semantic_drift.toFixed(4)}`,
        tone: res.text_saved_pct >= 0 ? 'good' : 'warn',
        sticker: 'compressed',
      });
      await loadHistory();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const handleVectorDelta = async () => {
    setErrMsg(null);
    const b = parseNumberVector(baseVec);
    if (!b.vector) {
      setErrMsg(`Baseline vector: ${b.reason}`);
      return;
    }
    const c = parseNumberVector(currVec);
    if (!c.vector) {
      setErrMsg(`Current vector: ${c.reason}`);
      return;
    }
    if (b.vector.length !== c.vector.length) {
      setErrMsg(`Vector lengths must match (${b.vector.length} vs ${c.vector.length}).`);
      return;
    }
    setBusy(true);
    try {
      const res = await api.compressGraphlink({
        baseline: b.vector,
        current: c.vector,
        epsilon,
        mode,
      });
      setVecRes(res);
      notify({
        title: `Graphlink ${res.mode} packed`,
        message: `${formatPct(res.saved_pct)} saved · ${res.compression_ratio.toFixed(2)}× ratio`,
        tone: res.saved_pct >= 0 ? 'good' : 'warn',
        sticker: 'compressed',
      });
      await loadHistory();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const recentHistory = [...history].slice(0, 16).reverse();

  return (
    <div className="space-y-5 octo-view-enter">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="octo-tabs" role="tablist">
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'toon'}
            className="octo-tab"
            onClick={() => {
              setTab('toon');
              setErrMsg(null);
            }}
          >
            TOON Studio
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'graphlink'}
            className="octo-tab"
            onClick={() => {
              setTab('graphlink');
              setErrMsg(null);
            }}
          >
            Graphlink v2
          </button>
        </div>
        <span className="text-xs text-muted">
          Starter fields are editable example inputs; metrics come strictly from live server runs.
        </span>
      </div>

      {errMsg ? <ErrorBanner message={errMsg} /> : null}

      {tab === 'toon' ? (
        <section className="octo-card p-5 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="text-xs font-semibold text-muted">Example input:</span>
              {TOON_EXAMPLE_INPUTS.map((ex) => (
                <button
                  key={ex.label}
                  type="button"
                  className="octo-pill hover:border-[var(--border-strong)]"
                  onClick={() => setJsonInput(ex.json)}
                >
                  {ex.label}
                </button>
              ))}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                className="octo-btn octo-btn-primary octo-btn-sm"
                disabled={busy || !canOperate}
                onClick={() => void handleEncodeToon()}
              >
                <Minimize2 className="h-3.5 w-3.5" />
                Encode JSON → TOON
              </button>
              <button
                type="button"
                className="octo-btn octo-btn-teal octo-btn-sm"
                disabled={busy || !canOperate}
                onClick={() => void handleDecodeToon()}
              >
                <ArrowLeftRight className="h-3.5 w-3.5" />
                Decode TOON → JSON
              </button>
            </div>
          </div>
          {!canOperate ? (
            <p className="text-[11px] text-muted">Requires operator or admin role.</p>
          ) : null}

          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
            <div>
              <label htmlFor="toon-json" className="octo-label">
                JSON (example input, editable)
              </label>
              <textarea
                id="toon-json"
                className="octo-textarea font-mono text-xs !min-h-[260px]"
                value={jsonInput}
                onChange={(e) => setJsonInput(e.target.value)}
              />
            </div>
            <div>
              <div className="flex items-center justify-between mb-1">
                <label htmlFor="toon-out" className="octo-label !mb-0">
                  TOON output
                </label>
                {toonText ? <CopyButton text={toonText} label="Copy TOON" /> : null}
              </div>
              <textarea
                id="toon-out"
                className="octo-textarea font-mono text-xs !min-h-[260px]"
                value={toonText}
                onChange={(e) => setToonText(e.target.value)}
                placeholder="Click Encode JSON → TOON to run the live encoder…"
              />
            </div>
          </div>

          {toonStats ? (
            <div className="grid grid-cols-1 gap-3 md:grid-cols-3">
              <div className="octo-inset p-3.5 space-y-2 text-xs">
                <div className="flex justify-between">
                  <span className="text-muted">Bytes saved</span>
                  <span
                    data-metric="toon-bytes-saved"
                    data-bind-color="delta"
                    className={`font-mono font-bold metric-${deltaTone(toonStats.bytes_saved_pct)}`}
                  >
                    {formatPct(toonStats.bytes_saved_pct)}
                  </span>
                </div>
                <div className="octo-meter">
                  <div
                    data-bind-color="delta"
                    className={`octo-meter-fill ${toonStats.bytes_saved_pct >= 0 ? 'bg-[var(--teal)]' : 'bg-[var(--rose)]'}`}
                    style={{ width: `${clampPct(toonStats.bytes_saved_pct)}%` }}
                  />
                </div>
                <div className="font-mono text-muted">
                  {formatBytes(toonStats.json_bytes)} → {formatBytes(toonStats.toon_bytes)}
                </div>
              </div>
              <div className="octo-inset p-3.5 space-y-2 text-xs">
                <div className="flex justify-between">
                  <span className="text-muted">Estimated tokens saved</span>
                  <span
                    data-metric="toon-tokens-saved"
                    data-bind-color="delta"
                    className={`font-mono font-bold metric-${deltaTone(toonStats.tokens_saved_pct)}`}
                  >
                    {formatPct(toonStats.tokens_saved_pct)}
                  </span>
                </div>
                <div className="octo-meter">
                  <div
                    data-bind-color="delta"
                    className={`octo-meter-fill ${toonStats.tokens_saved_pct >= 0 ? 'bg-[var(--teal)]' : 'bg-[var(--rose)]'}`}
                    style={{ width: `${clampPct(toonStats.tokens_saved_pct)}%` }}
                  />
                </div>
                <div className="font-mono text-muted">
                  {toonStats.json_est_tokens} → {toonStats.toon_est_tokens} tokens
                </div>
              </div>
              <div className="octo-inset p-3.5 flex flex-col justify-between text-xs gap-2">
                <div className="flex items-center justify-between">
                  <span className="text-muted">Round-trip</span>
                  <StatusPill tone={toonStats.roundtrip_lossless ? 'good' : 'warn'}>
                    {toonStats.roundtrip_lossless ? 'Lossless' : 'Check diff'}
                  </StatusPill>
                </div>
                <div className="font-mono text-muted">
                  Encode {formatUs(toonStats.elapsed_us)}
                  {decodeUs !== null ? ` · Decode ${formatUs(decodeUs)}` : ''}
                </div>
              </div>
            </div>
          ) : null}
        </section>
      ) : (
        <section className="octo-card p-5 space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="octo-tabs" role="tablist">
              <button
                type="button"
                role="tab"
                aria-selected={glSub === 'context'}
                className="octo-tab"
                onClick={() => setGlSub('context')}
              >
                Context Delta
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={glSub === 'vector'}
                className="octo-tab"
                onClick={() => setGlSub('vector')}
              >
                Vector Delta
              </button>
            </div>

            <div className="flex flex-wrap items-center gap-4 text-xs">
              <label className="flex items-center gap-2">
                <span className="text-muted font-semibold">Epsilon</span>
                <input
                  type="range"
                  min={0}
                  max={0.25}
                  step={0.005}
                  value={epsilon}
                  onChange={(e) => setEpsilon(Number(e.target.value))}
                  className="octo-range !w-28"
                  aria-label="Epsilon threshold"
                />
                <span className="font-mono w-11 text-ink tabular">{epsilon.toFixed(3)}</span>
              </label>
              <div className="flex items-center gap-1">
                {GRAPHLINK_MODES.map((m) => (
                  <button
                    key={m.id}
                    type="button"
                    title={m.hint}
                    onClick={() => setMode(m.id)}
                    className={`octo-btn octo-btn-sm font-mono ${mode === m.id ? 'octo-btn-teal' : ''}`}
                  >
                    {m.label}
                  </button>
                ))}
              </div>
            </div>
          </div>

          {glSub === 'context' ? (
            <div className="space-y-4">
              <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                <div>
                  <label htmlFor="gl-prev" className="octo-label">
                    Previous text (example input)
                  </label>
                  <textarea
                    id="gl-prev"
                    className="octo-textarea text-xs !min-h-[150px]"
                    value={prevText}
                    onChange={(e) => setPrevText(e.target.value)}
                  />
                </div>
                <div>
                  <label htmlFor="gl-curr" className="octo-label">
                    Current text (example input)
                  </label>
                  <textarea
                    id="gl-curr"
                    className="octo-textarea text-xs !min-h-[150px]"
                    value={currText}
                    onChange={(e) => setCurrText(e.target.value)}
                  />
                </div>
              </div>
              <button
                type="button"
                className="octo-btn octo-btn-primary"
                disabled={busy || !canOperate}
                onClick={() => void handleContextDelta()}
              >
                <Sparkles className="h-4 w-4" />
                Compute Context Delta
              </button>
              {!canOperate ? (
                <p className="text-[11px] text-muted">Requires operator or admin role.</p>
              ) : null}

              {ctxRes ? (
                <div className="space-y-3">
                  <div className="grid grid-cols-2 gap-3 md:grid-cols-4 text-xs">
                    <div className="octo-inset p-3">
                      <div className="text-muted">Text saved</div>
                      <div
                        data-metric="ctx-text-saved"
                        data-bind-color="delta"
                        className={`mt-0.5 font-mono text-lg font-bold metric-${deltaTone(ctxRes.text_saved_pct)}`}
                      >
                        {formatPct(ctxRes.text_saved_pct)}
                      </div>
                      <div className="font-mono text-muted">
                        {formatBytes(ctxRes.text_raw_bytes)} → {formatBytes(ctxRes.text_delta_bytes)}
                      </div>
                    </div>
                    <div className="octo-inset p-3">
                      <div className="text-muted">Vector saved</div>
                      <div
                        data-metric="ctx-vec-saved"
                        data-bind-color="delta"
                        className={`mt-0.5 font-mono text-lg font-bold metric-${deltaTone(ctxRes.vector_stats.saved_pct)}`}
                      >
                        {formatPct(ctxRes.vector_stats.saved_pct)}
                      </div>
                      <div className="font-mono text-muted">
                        {ctxRes.vector_stats.compression_ratio.toFixed(2)}× ({ctxRes.vector_stats.mode})
                      </div>
                    </div>
                    <div className="octo-inset p-3">
                      <div className="text-muted">Semantic drift</div>
                      <div className="mt-0.5 font-mono text-lg font-bold text-ink tabular">
                        {ctxRes.semantic_drift.toFixed(4)}
                      </div>
                      <div className="font-mono text-muted">
                        Cosine {ctxRes.vector_stats.cosine_similarity.toFixed(4)}
                      </div>
                    </div>
                    <div className="octo-inset p-3">
                      <div className="text-muted">Segments</div>
                      <div className="mt-1 flex flex-wrap gap-1">
                        <StatusPill tone={ctxRes.added_segments.length > 0 ? 'good' : 'neutral'}>+{ctxRes.added_segments.length}</StatusPill>
                        <StatusPill tone="neutral">={ctxRes.unchanged_count}</StatusPill>
                        <StatusPill tone={ctxRes.removed_count > 0 ? 'bad' : 'neutral'}>-{ctxRes.removed_count}</StatusPill>
                      </div>
                    </div>
                  </div>
                  {ctxRes.added_segments.length > 0 ? (
                    <div className="octo-inset p-3 space-y-1 text-xs">
                      <div className="font-semibold text-secondary">Added segments</div>
                      {ctxRes.added_segments.map((seg, i) => (
                        <div key={i} className="font-mono text-[var(--kelp)]">
                          + {seg}
                        </div>
                      ))}
                    </div>
                  ) : null}
                </div>
              ) : null}
            </div>
          ) : (
            <div className="space-y-4">
              <div className="flex flex-wrap items-center gap-2 text-xs">
                <span className="text-muted font-semibold">Example input:</span>
                {[16, 64, 128].map((dims) => (
                  <button
                    key={dims}
                    type="button"
                    className="octo-pill"
                    onClick={() => {
                      const pair = makeExampleVectorPair(dims);
                      setBaseVec(pair.baseline);
                      setCurrVec(pair.current);
                    }}
                  >
                    {dims}-d sparse drift
                  </button>
                ))}
              </div>
              <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                <div>
                  <label htmlFor="gl-base" className="octo-label">
                    Baseline vector (comma-separated or JSON array)
                  </label>
                  <textarea
                    id="gl-base"
                    className="octo-textarea font-mono text-xs !min-h-[120px]"
                    value={baseVec}
                    onChange={(e) => setBaseVec(e.target.value)}
                  />
                </div>
                <div>
                  <label htmlFor="gl-next" className="octo-label">
                    Current vector
                  </label>
                  <textarea
                    id="gl-next"
                    className="octo-textarea font-mono text-xs !min-h-[120px]"
                    value={currVec}
                    onChange={(e) => setCurrVec(e.target.value)}
                  />
                </div>
              </div>
              <button
                type="button"
                className="octo-btn octo-btn-primary"
                disabled={busy || !canOperate}
                onClick={() => void handleVectorDelta()}
              >
                <Minimize2 className="h-4 w-4" />
                Compress Vector Delta
              </button>
              {!canOperate ? (
                <p className="text-[11px] text-muted">Requires operator or admin role.</p>
              ) : null}

              {vecRes ? (
                <div className="space-y-3 text-xs">
                  <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
                    <div className="octo-inset p-3">
                      <div className="text-muted">Bytes saved</div>
                      <div
                        data-metric="gl-saved"
                        data-bind-color="delta"
                        className={`mt-0.5 font-mono text-lg font-bold metric-${deltaTone(vecRes.saved_pct)}`}
                      >
                        {formatPct(vecRes.saved_pct)}
                      </div>
                      <div className="font-mono text-muted">
                        {formatBytes(vecRes.raw_bytes)} → {formatBytes(vecRes.compressed_bytes)} ({vecRes.compression_ratio.toFixed(2)}×)
                      </div>
                    </div>
                    <div className="octo-inset p-3">
                      <div className="text-muted">Cosine similarity</div>
                      <div className="mt-0.5 font-mono text-lg font-bold text-ink tabular">
                        {vecRes.cosine_similarity.toFixed(5)}
                      </div>
                      <div className="font-mono text-muted">RMSE {vecRes.rmse.toFixed(5)}</div>
                    </div>
                    <div className="octo-inset p-3">
                      <div className="text-muted">Timing</div>
                      <div className="mt-0.5 font-mono font-bold text-ink">
                        Enc {formatUs(vecRes.encode_us)}
                      </div>
                      <div className="font-mono text-muted">Dec {formatUs(vecRes.decode_us)}</div>
                    </div>
                    <div className="octo-inset p-3">
                      <div className="text-muted">BLAKE3 digest</div>
                      <div className="mt-0.5 font-mono text-ink truncate" title={vecRes.blake3}>
                        {shortHash(vecRes.blake3, 10, 6)}
                      </div>
                      <div className="font-mono text-muted">
                        Max err {vecRes.max_abs_error.toFixed(4)}
                      </div>
                    </div>
                  </div>
                  <div className="octo-inset p-3 space-y-1.5">
                    <div className="flex justify-between">
                      <span className="text-secondary font-semibold">
                        Kept {vecRes.kept_dims} / {vecRes.dimensions} dims ({vecRes.pruned_dims} pruned)
                      </span>
                      <span className="font-mono text-muted">
                        Sparsity {formatPct(vecRes.sparsity_pct)}
                      </span>
                    </div>
                    <div className="octo-meter">
                      <div
                        className="octo-meter-fill bg-[var(--violet)]"
                        style={{
                          width: `${clampPct((vecRes.kept_dims / Math.max(1, vecRes.dimensions)) * 100)}%`,
                        }}
                      />
                    </div>
                  </div>
                </div>
              ) : null}
            </div>
          )}
        </section>
      )}

      {/* Live Compression History SVG chart */}
      <section className="octo-card p-5 space-y-3">
        <h2 className="text-base font-bold text-ink">Compression history</h2>
        {historyErr ? (
          <ErrorBanner
            title="Could not load history"
            message={historyErr}
            onRetry={() => void loadHistory()}
          />
        ) : recentHistory.length === 0 ? (
          <EmptyState
            compact
            sticker="compressed"
            title="No compression runs yet"
            description="Encode a TOON payload or run a Graphlink v2 delta above to chart real savings recorded by this node."
          />
        ) : (
          <div className="octo-inset p-3 overflow-x-auto">
            <svg
              viewBox="0 0 720 160"
              className="w-full min-w-[420px] h-36 block"
              role="img"
              aria-label="Recent compression savings percentage chart"
            >
              {[0, 50, 100].map((tick) => {
                const y = 128 - (tick / 100) * 104;
                return (
                  <g key={tick}>
                    <line x1={44} y1={y} x2={704} y2={y} stroke="var(--border)" strokeDasharray={tick === 0 ? undefined : '3 4'} />
                    <text x={38} y={y + 3.5} textAnchor="end" fontSize="10" fill="var(--ink-muted)" className="font-mono">
                      {tick}%
                    </text>
                  </g>
                );
              })}
              {recentHistory.map((item, idx) => {
                const saved = item.saved_pct ?? item.bytes_saved_pct ?? 0;
                const slot = 650 / recentHistory.length;
                const w = Math.min(34, Math.max(12, slot * 0.62));
                const x = 50 + idx * slot + (slot - w) / 2;
                const h = (clampPct(Math.max(0, saved)) / 100) * 104;
                const label = String(item.codec ?? item.kind ?? item.mode ?? 'run');
                return (
                  <g key={item.id ?? idx}>
                    <title>{`${label}: ${formatPct(saved)} saved`}</title>
                    <rect
                      x={x}
                      y={128 - h}
                      width={w}
                      height={Math.max(2, h)}
                      rx={3}
                      fill={saved < 0 ? 'var(--rose)' : label.toLowerCase().includes('toon') ? 'var(--teal)' : 'var(--violet)'}
                    />
                    <text x={x + w / 2} y={145} textAnchor="middle" fontSize="9.5" fill="var(--ink-muted)">
                      {label.slice(0, 7)}
                    </text>
                  </g>
                );
              })}
            </svg>
          </div>
        )}
      </section>
    </div>
  );
}
