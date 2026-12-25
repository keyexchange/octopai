// OctopAI v1.1.1 — Fuel-Metered WebAssembly Actor Sandbox View
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useRef, useState, type ChangeEvent, type DragEvent, type FormEvent } from 'react';
import { Box, Play, ShieldAlert, Upload } from 'lucide-react';
import {
  EmptyState,
  ErrorBanner,
  LoadingBlock,
  StatusPill,
} from '../components/Primitives';
import type { NotifyFn } from '../components/ToastHost';
import { api, errorMessage } from '../lib/api';
import {
  bytesToBase64,
  clampPct,
  formatBytes,
  formatDateTime,
  formatUs,
  hasRole,
  isValidWasmHeader,
  MAX_WASM_BYTES,
  normalizeWasmExport,
  pluralize,
  shortHash,
} from '../lib/format';
import { WASM_DEFAULT_ARGS } from '../lib/presets';
import type { UserRole, WasmModuleInfo, WasmRunRecord } from '../lib/types';

interface SandboxViewProps {
  userRole: UserRole;
  onRefreshStatus: () => Promise<void> | void;
  notify: NotifyFn;
}

export function SandboxView({ userRole, onRefreshStatus, notify }: SandboxViewProps) {
  const [modules, setModules] = useState<WasmModuleInfo[]>([]);
  const [runs, setRuns] = useState<WasmRunRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [errMsg, setErrMsg] = useState<string | null>(null);

  const [selectedId, setSelectedId] = useState('');
  const selectedIdRef = useRef('');
  selectedIdRef.current = selectedId;
  const [fnName, setFnName] = useState('');
  const [argInputs, setArgInputs] = useState<string[]>([]);
  const [fuelLimit, setFuelLimit] = useState(50_000);
  const [memoryPages, setMemoryPages] = useState(4);
  const [running, setRunning] = useState(false);
  const [lastRun, setLastRun] = useState<WasmRunRecord | null>(null);

  // Upload
  const [uploadName, setUploadName] = useState('');
  const [uploadDesc, setUploadDesc] = useState('');
  const [uploadB64, setUploadB64] = useState('');
  const [uploadFileLabel, setUploadFileLabel] = useState('');
  const [uploading, setUploading] = useState(false);
  const [dragging, setDragging] = useState(false);

  const canExec = hasRole(userRole, 'operator');

  const selectFunction = useCallback((name: string, paramLen: number) => {
    setFnName(name);
    const defaults = WASM_DEFAULT_ARGS[name];
    if (defaults && defaults.length === paramLen) {
      setArgInputs([...defaults]);
    } else {
      setArgInputs(Array.from({ length: paramLen }, () => '1'));
    }
  }, []);

  const selectModule = useCallback(
    (mod: WasmModuleInfo) => {
      setSelectedId(mod.id);
      const exps = (mod.exports ?? []).map(normalizeWasmExport);
      if (exps.length > 0) {
        selectFunction(exps[0].name, exps[0].params.length);
      } else {
        setFnName('');
        setArgInputs([]);
      }
    },
    [selectFunction],
  );

  const load = useCallback(async () => {
    try {
      const res = await api.getSandboxModules();
      setModules(res.modules ?? []);
      setRuns(res.recent_runs ?? []);
      setErrMsg(null);
      if (res.modules?.length) {
        const currentId = selectedIdRef.current;
        if (!currentId || !res.modules.some((m) => m.id === currentId)) {
          selectModule(res.modules[0]);
        }
      }
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setLoading(false);
    }
  }, [selectModule]);

  useEffect(() => {
    void load();
  }, [load]);

  const activeMod = modules.find((m) => m.id === selectedId) ?? null;
  const activeExports = (activeMod?.exports ?? []).map(normalizeWasmExport);
  const activeExport = activeExports.find((e) => e.name === fnName) ?? null;

  const handleRun = async (e: FormEvent) => {
    e.preventDefault();
    if (!activeMod || !fnName) return;
    setErrMsg(null);
    const parsedArgs: number[] = [];
    for (const raw of argInputs) {
      const trimmed = raw.trim();
      if (!/^-?\d+$/.test(trimmed)) {
        setErrMsg(`Argument "${raw}" must be an integer.`);
        return;
      }
      const n = Number(trimmed);
      if (!Number.isSafeInteger(n)) {
        setErrMsg(`Argument "${raw}" is outside safe integer range.`);
        return;
      }
      parsedArgs.push(n);
    }
    setRunning(true);
    try {
      const res = await api.executeSandbox({
        module_id: activeMod.id,
        function: fnName,
        args: parsedArgs,
        fuel_limit: fuelLimit,
        max_memory_pages: memoryPages,
      });
      setLastRun(res.run);
      notify({
        title:
          res.run.status === 'ok'
            ? `${fnName} completed`
            : res.run.status === 'out_of_fuel'
              ? 'Runaway actor contained (out of fuel)'
              : `Sandbox ${res.run.status}`,
        message: `Fuel ${res.run.fuel_consumed.toLocaleString()} / ${res.run.fuel_limit.toLocaleString()} · ${formatUs(res.run.elapsed_us)}`,
        tone: res.run.status === 'ok' ? 'good' : res.run.status === 'out_of_fuel' ? 'warn' : 'bad',
        sticker: 'sandbox',
      });
      await Promise.all([load(), Promise.resolve(onRefreshStatus())]);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setRunning(false);
    }
  };

  const ingestFile = async (file: File) => {
    setErrMsg(null);
    if (file.size > MAX_WASM_BYTES) {
      setErrMsg(`File is ${formatBytes(file.size)}; maximum allowed is 256 KiB.`);
      return;
    }
    let buf: ArrayBuffer;
    try {
      buf = await file.arrayBuffer();
    } catch {
      setErrMsg('Could not read the selected file.');
      return;
    }
    const bytes = new Uint8Array(buf);
    if (!isValidWasmHeader(bytes)) {
      setErrMsg('Not a valid WebAssembly binary (missing \\0asm v1 header).');
      return;
    }
    setUploadB64(bytesToBase64(bytes));
    setUploadFileLabel(`${file.name} (${formatBytes(file.size)})`);
    if (!uploadName.trim()) {
      setUploadName(file.name.replace(/\.wasm$/i, '').slice(0, 48));
    }
  };

  const handleFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = '';
    if (file) void ingestFile(file);
  };

  const handleDrop = (e: DragEvent<HTMLLabelElement>) => {
    e.preventDefault();
    setDragging(false);
    const file = e.dataTransfer.files?.[0];
    if (file) void ingestFile(file);
  };

  const handleUpload = async (e: FormEvent) => {
    e.preventDefault();
    if (!uploadB64 || !uploadName.trim()) {
      setErrMsg('Choose a valid .wasm file and provide a module name.');
      return;
    }
    setUploading(true);
    setErrMsg(null);
    try {
      const mod = await api.uploadSandbox({
        name: uploadName.trim(),
        description: uploadDesc.trim() || 'Uploaded custom WebAssembly actor',
        wasm_b64: uploadB64,
      });
      setUploadName('');
      setUploadDesc('');
      setUploadB64('');
      setUploadFileLabel('');
      notify({
        title: `Uploaded ${mod.name}`,
        message: 'Validated with zero host imports.',
        tone: 'good',
        sticker: 'sandbox',
      });
      await load();
      selectModule(mod);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setUploading(false);
    }
  };

  if (loading && modules.length === 0) {
    return <LoadingBlock label="Loading WebAssembly modules…" />;
  }

  const fuelPct = lastRun
    ? clampPct((lastRun.fuel_consumed / Math.max(1, lastRun.fuel_limit)) * 100)
    : 0;

  return (
    <div className="space-y-5 octo-view-enter">
      {errMsg ? <ErrorBanner message={errMsg} /> : null}

      <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
        {/* Module browser + upload */}
        <div className="xl:col-span-5 space-y-4">
          <section className="octo-card p-5 space-y-3">
            <h2 className="text-base font-bold text-ink">Actor modules</h2>
            {modules.length === 0 ? (
              <EmptyState compact sticker="sandbox" title="No modules loaded" description="Upload a .wasm module below." />
            ) : (
              <div className="space-y-2">
                {modules.map((mod) => {
                  const active = mod.id === selectedId;
                  const digest = mod.blake3 ?? mod.digest ?? mod.sha256;
                  return (
                    <button
                      key={mod.id}
                      type="button"
                      onClick={() => selectModule(mod)}
                      className={`w-full text-left rounded-xl border p-3 transition ${
                        active
                          ? 'border-[var(--coral)] bg-[var(--coral-soft)]'
                          : 'border-[var(--border)] bg-[var(--bg-inset)] hover:border-[var(--border-strong)]'
                      }`}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="inline-flex items-center gap-2 font-mono text-xs font-bold text-ink">
                          <Box className="h-3.5 w-3.5 text-coral" />
                          {mod.name || mod.id}
                        </span>
                        <StatusPill tone={mod.builtin ?? mod.is_builtin ? 'info' : 'neutral'}>
                          {mod.builtin ?? mod.is_builtin ? 'Built-in' : 'Custom'}
                        </StatusPill>
                      </div>
                      <p className="mt-1 text-xs text-muted">{mod.description}</p>
                      <div className="mt-1.5 flex flex-wrap gap-2 text-[10.5px] font-mono text-muted">
                        <span>{pluralize(mod.exports.length, 'export')}</span>
                        {mod.size_bytes !== undefined ? <span>{formatBytes(mod.size_bytes)}</span> : null}
                        {digest ? <span>{shortHash(digest, 8, 4)}</span> : null}
                      </div>
                    </button>
                  );
                })}
              </div>
            )}
          </section>

          <form onSubmit={handleUpload} className="octo-card p-5 space-y-3">
            <h2 className="text-sm font-bold text-ink">Upload custom .wasm</h2>
            <p className="text-xs text-muted">
              Max 256 KiB. Modules requesting host imports are rejected by the sandbox.
            </p>
            <label
              onDragOver={(e) => {
                e.preventDefault();
                setDragging(true);
              }}
              onDragLeave={() => setDragging(false)}
              onDrop={handleDrop}
              className={`flex flex-col items-center justify-center gap-1.5 rounded-xl border-2 border-dashed p-4 text-center text-xs cursor-pointer transition focus-within:ring-2 focus-within:ring-[var(--focus-ring)] ${
                dragging
                  ? 'border-[var(--teal)] bg-[var(--teal-soft)]'
                  : 'border-[var(--border-strong)] bg-[var(--bg-inset)]'
              }`}
            >
              <Upload className="h-5 w-5 text-teal" />
              <span className="font-semibold text-ink">
                {uploadFileLabel || 'Drop a .wasm file or click to browse'}
              </span>
              <input
                type="file"
                accept=".wasm,application/wasm"
                onChange={handleFileChange}
                className="sr-only"
                aria-label="Upload Wasm file"
              />
            </label>
            <input
              type="text"
              className="octo-input"
              placeholder="Module name"
              aria-label="Module name"
              value={uploadName}
              onChange={(e) => setUploadName(e.target.value)}
            />
            <input
              type="text"
              className="octo-input"
              placeholder="Short description"
              aria-label="Module description"
              value={uploadDesc}
              onChange={(e) => setUploadDesc(e.target.value)}
            />
            <button
              type="submit"
              className="octo-btn octo-btn-teal w-full"
              disabled={!canExec || uploading || !uploadB64}
            >
              {uploading ? 'Validating…' : 'Upload & Validate'}
            </button>
            {!canExec ? (
              <p className="text-[11px] text-muted">Uploading custom modules requires operator or admin role.</p>
            ) : null}
          </form>
        </div>

        {/* Runner & fuel gauge */}
        <div className="xl:col-span-7 space-y-4">
          <form onSubmit={handleRun} className="octo-card p-5 space-y-4">
            <div className="flex items-center justify-between gap-2">
              <div>
                <h2 className="text-base font-bold text-ink">
                  {activeMod ? `Run ${activeMod.name || activeMod.id}` : 'Select a module'}
                </h2>
                <p className="text-xs text-muted">
                  Deterministic fuel-metered execution with isolated linear memory.
                </p>
              </div>
              {activeMod?.id === 'octo-spin-guard' ? (
                <StatusPill tone="warn">
                  <ShieldAlert className="h-3 w-3" />
                  Runaway trap test
                </StatusPill>
              ) : null}
            </div>

            <div>
              <label htmlFor="wasm-fn" className="octo-label">
                Exported function
              </label>
              <select
                id="wasm-fn"
                className="octo-select font-mono text-xs"
                value={fnName}
                onChange={(e) => {
                  const found = activeExports.find((x) => x.name === e.target.value);
                  if (found) selectFunction(found.name, found.params.length);
                }}
              >
                {activeExports.map((ex) => (
                  <option key={ex.name} value={ex.name}>
                    {ex.name}({ex.params.join(', ')})
                    {ex.results.length ? ` -> ${ex.results.join(', ')}` : ''}
                  </option>
                ))}
              </select>
            </div>

            {activeExport && activeExport.params.length > 0 ? (
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                {activeExport.params.map((param, idx) => (
                  <div key={`${fnName}-${idx}`}>
                    <label htmlFor={`wasm-arg-${idx}`} className="octo-label font-mono text-[11px]">
                      {param}
                    </label>
                    <input
                      id={`wasm-arg-${idx}`}
                      type="text"
                      inputMode="numeric"
                      className="octo-input font-mono text-xs"
                      value={argInputs[idx] ?? '0'}
                      onChange={(e) =>
                        setArgInputs((prev) => prev.map((v, i) => (i === idx ? e.target.value : v)))
                      }
                    />
                  </div>
                ))}
              </div>
            ) : null}

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 text-xs">
              <div>
                <label htmlFor="wasm-fuel" className="octo-label">
                  Fuel limit: <span className="font-mono">{fuelLimit.toLocaleString()}</span>
                </label>
                <input
                  id="wasm-fuel"
                  type="range"
                  min={1000}
                  max={500_000}
                  step={1000}
                  value={fuelLimit}
                  onChange={(e) => setFuelLimit(Number(e.target.value))}
                  className="octo-range"
                />
              </div>
              <div>
                <label htmlFor="wasm-mem" className="octo-label">
                  Memory pages: <span className="font-mono">{memoryPages}</span> ({memoryPages * 64} KiB)
                </label>
                <input
                  id="wasm-mem"
                  type="range"
                  min={1}
                  max={32}
                  step={1}
                  value={memoryPages}
                  onChange={(e) => setMemoryPages(Number(e.target.value))}
                  className="octo-range"
                />
              </div>
            </div>

            <button
              type="submit"
              className="octo-btn octo-btn-primary w-full"
              disabled={!canExec || running || !activeMod || !fnName}
            >
              <Play className="h-4 w-4" />
              {running ? 'Executing…' : 'Run in Sandbox'}
            </button>
            {!canExec ? (
              <p className="text-[11px] text-muted">Requires operator or admin role.</p>
            ) : null}

            {lastRun ? (
              <div className="octo-panel p-4 space-y-3 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-mono font-bold text-ink">
                    {lastRun.module_id}::{lastRun.function}({lastRun.args.join(', ')})
                  </span>
                  <StatusPill
                    tone={
                      lastRun.status === 'ok'
                        ? 'good'
                        : lastRun.status === 'out_of_fuel'
                          ? 'warn'
                          : 'bad'
                    }
                  >
                    {lastRun.status === 'out_of_fuel'
                      ? 'Contained · out of fuel'
                      : lastRun.status}
                  </StatusPill>
                </div>
                <div className="font-mono text-lg font-bold text-ink">
                  {lastRun.result !== null
                    ? `Result: [${lastRun.result.join(', ')}]`
                    : lastRun.error_message || 'Halted cleanly with no return value'}
                </div>
                <div className="space-y-1">
                  <div className="flex justify-between font-mono text-muted">
                    <span>
                      Fuel {lastRun.fuel_consumed.toLocaleString()} / {lastRun.fuel_limit.toLocaleString()}
                    </span>
                    <span>
                      {fuelPct.toFixed(1)}% · {formatUs(lastRun.elapsed_us)}
                    </span>
                  </div>
                  <div className="octo-meter">
                    <div
                      className="octo-meter-fill"
                      style={{
                        width: `${fuelPct}%`,
                        backgroundColor:
                          lastRun.status === 'out_of_fuel' ? 'var(--amber)' : 'var(--teal)',
                      }}
                    />
                  </div>
                </div>
              </div>
            ) : null}
          </form>

          {/* Recent runs */}
          <section className="octo-card p-5 space-y-3">
            <h2 className="text-base font-bold text-ink">Recent sandbox runs</h2>
            {runs.length === 0 ? (
              <EmptyState
                compact
                sticker="sandbox"
                title="No runs yet"
                description="Run a built-in module like octo-math or test fuel containment with octo-spin-guard."
              />
            ) : (
              <div className="octo-table-wrap">
                <table className="octo-table">
                  <thead>
                    <tr>
                      <th>Call</th>
                      <th>Status</th>
                      <th>Result</th>
                      <th>Fuel</th>
                      <th>Time</th>
                    </tr>
                  </thead>
                  <tbody>
                    {runs.map((r) => (
                      <tr key={r.id}>
                        <td className="font-mono text-xs text-ink">
                          {r.module_id}::{r.function}({r.args.join(', ')})
                        </td>
                        <td>
                          <StatusPill
                            tone={
                              r.status === 'ok'
                                ? 'good'
                                : r.status === 'out_of_fuel'
                                  ? 'warn'
                                  : 'bad'
                            }
                          >
                            {r.status}
                          </StatusPill>
                        </td>
                        <td className="font-mono text-xs">
                          {r.result !== null ? r.result.join(', ') : r.error_message || '—'}
                        </td>
                        <td className="font-mono text-xs tabular">
                          {r.fuel_consumed.toLocaleString()} / {r.fuel_limit.toLocaleString()}
                        </td>
                        <td className="text-muted whitespace-nowrap">{formatDateTime(r.created_at)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        </div>
      </div>
    </div>
  );
}
