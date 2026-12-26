// OctopAI v2.0.0 — Protocols View: MCP 2026-07-28, A2A 1.0, Mesh Pub/Sub & 300 ms Voice Loop
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { Mic, Play, Plus, Radio, RefreshCw, Send, Wifi, WifiOff } from 'lucide-react';
import {
  EmptyState,
  ErrorBanner,
  JsonBlock,
  LoadingBlock,
  StatusPill,
  TabList,
  tabPanelProps,
  type TabDef,
} from '../components/Primitives';
import type { NotifyFn } from '../components/ToastHost';
import { api, buildVoiceWsUrl, errorMessage, MCP_PROTOCOL_VERSION } from '../lib/api';
import {
  buildPcmProbeFrame,
  clampPct,
  formatDateTime,
  formatMs,
  hasRole,
  latencyTone,
  pluralize,
  VOICE_BUDGET_MS,
  VOICE_REASON_BUDGET_MS,
  VOICE_STT_BUDGET_MS,
  VOICE_TTS_BUDGET_MS,
} from '../lib/format';
import type {
  LinksStatusResponse,
  McpCatalogResponse,
  MeshEventsResponse,
  PeerNode,
  UserRole,
  VoiceProbeResponse,
} from '../lib/types';

interface ProtocolsViewProps {
  userRole: UserRole;
  notify: NotifyFn;
}

type ProtoTab = 'mcp' | 'a2a' | 'mesh' | 'links' | 'voice';

const PROTOCOL_TABS: ReadonlyArray<TabDef<ProtoTab>> = [
  { id: 'mcp', label: `MCP ${MCP_PROTOCOL_VERSION}` },
  { id: 'a2a', label: 'A2A 1.0 & Peers' },
  { id: 'mesh', label: 'Mesh Pub/Sub' },
  { id: 'links', label: 'Direct Links' },
  { id: 'voice', label: 'Voice Loop (300 ms)' },
];

interface SpeechRecognitionLike {
  lang: string;
  interimResults: boolean;
  onresult: ((ev: { results: ArrayLike<ArrayLike<{ transcript: string }>> }) => void) | null;
  onerror: (() => void) | null;
  onend: (() => void) | null;
  start: () => void;
  stop: () => void;
}

function getSpeechRecognitionCtor(): (new () => SpeechRecognitionLike) | null {
  const w = window as unknown as {
    SpeechRecognition?: new () => SpeechRecognitionLike;
    webkitSpeechRecognition?: new () => SpeechRecognitionLike;
  };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition ?? null;
}

export function ProtocolsView({ userRole, notify }: ProtocolsViewProps) {
  const [tab, setTab] = useState<ProtoTab>('mcp');
  const [errMsg, setErrMsg] = useState<string | null>(null);

  // MCP
  const [catalog, setCatalog] = useState<McpCatalogResponse | null>(null);
  const [loadingMcp, setLoadingMcp] = useState(true);
  const [toolName, setToolName] = useState('octopai_bft_verify');
  const [toolArgs, setToolArgs] = useState('{}');
  const [threadId, setThreadId] = useState('thread-studio-1');
  const [mcpOut, setMcpOut] = useState<{
    result: unknown;
    echoedThreadId: string | null;
    protocolVersion: string | null;
  } | null>(null);
  const [srvName, setSrvName] = useState('');
  const [srvUrl, setSrvUrl] = useState('');

  // A2A & Peers
  const [agentCard, setAgentCard] = useState<Record<string, unknown> | null>(null);
  const [loadingA2a, setLoadingA2a] = useState(false);
  const [a2aText, setA2aText] = useState('Summarize current BFT quorum safety guarantees.');
  const [a2aOut, setA2aOut] = useState<unknown>(null);
  const [peers, setPeers] = useState<PeerNode[]>([]);
  const [peersError, setPeersError] = useState<string | null>(null);
  const [peerName, setPeerName] = useState('');
  const [peerUrl, setPeerUrl] = useState('');

  // Mesh
  const [keyFilter, setKeyFilter] = useState('octopai/**');
  const [mesh, setMesh] = useState<MeshEventsResponse | null>(null);
  const [loadingMesh, setLoadingMesh] = useState(false);
  const [pubKey, setPubKey] = useState('octopai/fabric/ping');
  const [pubPayload, setPubPayload] = useState('{"note": "hello from studio"}');

  // Direct Links
  const [links, setLinks] = useState<LinksStatusResponse | null>(null);
  const [loadingLinks, setLoadingLinks] = useState(false);
  const [linksError, setLinksError] = useState<string | null>(null);

  // Voice loop
  const [transcript, setTranscript] = useState('Check fabric health and current ledger balance.');
  const [sttMsInput, setSttMsInput] = useState('');
  const [voiceRes, setVoiceRes] = useState<VoiceProbeResponse | null>(null);
  const [wsState, setWsState] = useState<'closed' | 'connecting' | 'open'>('closed');
  const [wsMessages, setWsMessages] = useState<VoiceProbeResponse[]>([]);
  const [listening, setListening] = useState(false);
  const wsRef = useRef<WebSocket | null>(null);
  const speechRef = useRef<SpeechRecognitionLike | null>(null);
  const meshSeqRef = useRef(0);
  const speechSupported = typeof window !== 'undefined' && getSpeechRecognitionCtor() !== null;

  const isAdmin = hasRole(userRole, 'admin');
  const isOperator = hasRole(userRole, 'operator');
  const canAgent = hasRole(userRole, 'agent');

  const loadMcp = useCallback(async () => {
    setLoadingMcp(true);
    try {
      const cat = await api.getMcpCatalog();
      setCatalog(cat);
      if (cat.tools?.length) {
        setToolName((prev) => (cat.tools.some((t) => t.name === prev) ? prev : cat.tools[0].name));
      }
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setLoadingMcp(false);
    }
  }, []);

  const loadA2a = useCallback(async () => {
    setLoadingA2a(true);
    try {
      const [card, peerList] = await Promise.allSettled([api.getAgentCard(), api.listPeers()]);
      if (card.status === 'fulfilled') setAgentCard(card.value);
      if (peerList.status === 'fulfilled') {
        setPeers(peerList.value);
        setPeersError(null);
      } else {
        // Do not show "no peers configured" when the list simply failed to load.
        setPeersError(errorMessage(peerList.reason, 'Could not load federated peers.'));
      }
    } finally {
      setLoadingA2a(false);
    }
  }, []);

  const loadMesh = useCallback(async (expr: string) => {
    const seq = ++meshSeqRef.current;
    setLoadingMesh(true);
    try {
      const res = await api.getMeshEvents(expr, 50);
      if (seq !== meshSeqRef.current) return;
      setMesh(res);
    } catch (err) {
      if (seq !== meshSeqRef.current) return;
      setErrMsg(errorMessage(err));
    } finally {
      if (seq === meshSeqRef.current) setLoadingMesh(false);
    }
  }, []);

  const loadLinks = useCallback(async () => {
    setLoadingLinks(true);
    try {
      const res = await api.getLinks();
      setLinks(res);
      setLinksError(null);
    } catch (err) {
      setLinksError(errorMessage(err, 'Could not load direct link status.'));
    } finally {
      setLoadingLinks(false);
    }
  }, []);

  useEffect(() => {
    setErrMsg(null);
    if (tab === 'mcp') void loadMcp();
    if (tab === 'a2a') void loadA2a();
    if (tab === 'links') void loadLinks();
  }, [tab, loadMcp, loadA2a, loadLinks]);

  useEffect(() => {
    if (tab !== 'mesh') return undefined;
    const timer = window.setTimeout(() => {
      void loadMesh(keyFilter);
    }, 250);
    return () => window.clearTimeout(timer);
  }, [tab, keyFilter, loadMesh]);

  useEffect(() => {
    return () => {
      wsRef.current?.close();
      wsRef.current = null;
      speechRef.current?.stop();
      speechRef.current = null;
    };
  }, []);

  const handleInvokeMcp = async (e: FormEvent) => {
    e.preventDefault();
    setErrMsg(null);
    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(toolArgs) as Record<string, unknown>;
    } catch {
      setErrMsg('Tool arguments must be valid JSON.');
      return;
    }
    try {
      const res = await api.callMcp('tools/call', { name: toolName, arguments: parsed }, threadId);
      setMcpOut(res);
      const rec =
        res.result && typeof res.result === 'object'
          ? (res.result as Record<string, unknown>)
          : null;
      const inner =
        rec?.result && typeof rec.result === 'object'
          ? (rec.result as Record<string, unknown>)
          : null;
      const hasError = Boolean(rec?.error || inner?.isError);
      notify({
        title: `MCP ${toolName}`,
        message: hasError ? 'MCP tool returned an error.' : 'JSON-RPC 2.0 response received.',
        tone: hasError ? 'bad' : 'info',
      });
    } catch (err) {
      setErrMsg(errorMessage(err));
    }
  };

  const handleRegisterMcp = async (e: FormEvent) => {
    e.preventDefault();
    if (!srvName.trim() || !srvUrl.trim()) {
      setErrMsg('Enter both a server name and URL.');
      return;
    }
    setErrMsg(null);
    try {
      await api.registerMcpServer({ name: srvName.trim(), url: srvUrl.trim() });
      setSrvName('');
      setSrvUrl('');
      notify({ title: 'External MCP server registered', tone: 'good' });
      await loadMcp();
    } catch (err) {
      setErrMsg(errorMessage(err));
    }
  };

  const handleSendA2a = async (e: FormEvent) => {
    e.preventDefault();
    setErrMsg(null);
    try {
      const res = await api.callA2a('message/send', {
        message: {
          role: 'user',
          parts: [{ kind: 'text', text: a2aText }],
        },
      });
      setA2aOut(res);
      const rec = res && typeof res === 'object' ? (res as Record<string, unknown>) : null;
      const inner =
        rec?.result && typeof rec.result === 'object'
          ? (rec.result as Record<string, unknown>)
          : null;
      const hasError = Boolean(rec?.error || inner?.isError);
      notify({
        title: hasError ? 'A2A call returned an error' : 'A2A task returned',
        tone: hasError ? 'bad' : 'good',
        sticker: hasError ? 'slashed' : 'routed',
      });
    } catch (err) {
      setErrMsg(errorMessage(err));
    }
  };

  const handleAddPeer = async (e: FormEvent) => {
    e.preventDefault();
    if (!peerName.trim() || !peerUrl.trim()) {
      setErrMsg('Enter both a peer name and URL.');
      return;
    }
    setErrMsg(null);
    try {
      await api.addPeer({ name: peerName.trim(), url: peerUrl.trim() });
      setPeerName('');
      setPeerUrl('');
      notify({ title: 'Peer added', tone: 'good' });
      await loadA2a();
    } catch (err) {
      setErrMsg(errorMessage(err));
    }
  };

  const handleProbePeer = async (peer: PeerNode) => {
    try {
      await api.probePeer(peer.id);
      notify({ title: `Probed ${peer.name}`, tone: 'info' });
      await loadA2a();
    } catch (err) {
      notify({ title: `Probe failed: ${peer.name}`, message: errorMessage(err), tone: 'bad' });
    }
  };

  const handlePublishMesh = async (e: FormEvent) => {
    e.preventDefault();
    setErrMsg(null);
    let parsed: unknown;
    try {
      parsed = JSON.parse(pubPayload);
    } catch {
      setErrMsg('Mesh payload must be valid JSON.');
      return;
    }
    try {
      await api.publishMesh({ key_expr: pubKey.trim(), payload: parsed });
      notify({ title: 'Published to mesh', message: pubKey.trim(), tone: 'good' });
      await loadMesh(keyFilter);
    } catch (err) {
      setErrMsg(errorMessage(err));
    }
  };

  const handleVoiceHttpProbe = async () => {
    setErrMsg(null);
    const trimmed = sttMsInput.trim();
    const stt = trimmed !== '' ? Number(trimmed) : Number.NaN;
    try {
      const res = await api.probeVoice({
        transcript: transcript.trim() || 'Status check',
        ...(trimmed !== '' && Number.isFinite(stt) && stt >= 0 ? { stt_ms: stt } : {}),
      });
      setVoiceRes(res);
      const budgetVal = res.budget?.total_ms ?? res.budget_ms ?? VOICE_BUDGET_MS;
      const within = res.within_total_budget ?? res.within_budget;
      notify({
        title: 'Voice turn measured',
        message: `${formatMs(res.total_ms)} vs ${budgetVal} ms budget`,
        tone: within === false ? 'warn' : 'good',
        sticker: 'voice',
      });
    } catch (err) {
      setErrMsg(errorMessage(err));
    }
  };

  const toggleVoiceWs = () => {
    if (wsRef.current && wsState !== 'closed') {
      const prev = wsRef.current;
      wsRef.current = null;
      prev.close();
      setWsState('closed');
      return;
    }
    setWsState('connecting');
    const ws = new WebSocket(buildVoiceWsUrl());
    wsRef.current = ws;
    ws.onopen = () => {
      if (wsRef.current !== ws) return;
      setWsState('open');
    };
    ws.onclose = () => {
      if (wsRef.current !== ws) return;
      setWsState('closed');
      wsRef.current = null;
    };
    ws.onerror = () => {
      if (wsRef.current !== ws) return;
      setErrMsg('Voice WebSocket could not connect.');
      setWsState('closed');
    };
    ws.onmessage = (ev) => {
      if (wsRef.current !== ws) return;
      try {
        const parsed = JSON.parse(String(ev.data)) as VoiceProbeResponse;
        setWsMessages((prev) => [parsed, ...prev].slice(0, 15));
        if (parsed.type === 'error') {
          const msg =
            typeof parsed.message === 'string' && parsed.message.trim()
              ? parsed.message
              : 'Voice WebSocket returned an error.';
          setErrMsg(msg);
          notify({ title: 'Voice WebSocket error', message: msg, tone: 'bad' });
          return;
        }
        if (
          parsed.total_ms !== undefined ||
          parsed.reason_ms !== undefined ||
          parsed.measured_reason_ms !== undefined
        ) {
          setVoiceRes(parsed);
        }
      } catch {
        // Ignore non-JSON frames.
      }
    };
  };

  const sendWsTurn = () => {
    if (!wsRef.current || wsState !== 'open' || !isOperator) return;
    const trimmed = sttMsInput.trim();
    const stt = trimmed !== '' ? Number(trimmed) : Number.NaN;
    wsRef.current.send(
      JSON.stringify({
        type: 'turn',
        transcript: transcript.trim() || 'Status check',
        ...(trimmed !== '' && Number.isFinite(stt) && stt >= 0 ? { stt_ms: stt } : {}),
      }),
    );
  };

  const sendWsPcm = () => {
    if (!wsRef.current || wsState !== 'open') return;
    wsRef.current.send(buildPcmProbeFrame(320));
  };

  const startSpeech = () => {
    const Ctor = getSpeechRecognitionCtor();
    if (!Ctor) return;
    speechRef.current?.stop();
    const rec = new Ctor();
    speechRef.current = rec;
    rec.lang = 'en-US';
    rec.interimResults = false;
    const startedAt = performance.now();
    rec.onresult = (ev) => {
      const spoken = ev.results?.[0]?.[0]?.transcript;
      if (spoken) {
        setTranscript(spoken);
        setSttMsInput(String(Math.round(performance.now() - startedAt)));
      }
    };
    rec.onerror = () => {
      if (speechRef.current === rec) speechRef.current = null;
      setListening(false);
    };
    rec.onend = () => {
      if (speechRef.current === rec) speechRef.current = null;
      setListening(false);
    };
    setListening(true);
    try {
      rec.start();
    } catch {
      // start() throws when the microphone is blocked or recognition is already running.
      if (speechRef.current === rec) speechRef.current = null;
      setListening(false);
      setErrMsg('Speech input could not start. Check microphone permission and try again.');
    }
  };

  const ringR = 78;
  const ringCirc = 2 * Math.PI * ringR;
  const totalVoiceMs = voiceRes?.total_ms ?? null;
  const voiceBudget = voiceRes?.budget?.total_ms ?? voiceRes?.budget_ms ?? VOICE_BUDGET_MS;
  const voiceSttMs = voiceRes?.reported_stt_ms ?? voiceRes?.stt_ms;
  const voiceReasonMs = voiceRes?.measured_reason_ms ?? voiceRes?.reason_ms;
  const voiceTtsMs = voiceRes?.reported_tts_ms ?? voiceRes?.tts_ms;
  const voiceSttBudget = voiceRes?.budget?.stt_ms ?? VOICE_STT_BUDGET_MS;
  const voiceReasonBudget = voiceRes?.budget?.reason_ms ?? VOICE_REASON_BUDGET_MS;
  const voiceTtsBudget = voiceRes?.budget?.tts_ms ?? VOICE_TTS_BUDGET_MS;
  const voiceFillPct = totalVoiceMs !== null ? clampPct((totalVoiceMs / voiceBudget) * 100) : 0;
  const externalServers = catalog?.external_servers ?? catalog?.servers ?? [];

  return (
    <div className="space-y-5 octo-view-enter">
      <TabList
        idBase="protocols"
        label="Protocols"
        tabs={PROTOCOL_TABS}
        active={tab}
        onChange={setTab}
      />

      {errMsg ? <ErrorBanner message={errMsg} /> : null}

      {/* MCP */}
      {tab === 'mcp' ? (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-12" {...tabPanelProps('protocols', 'mcp')}>
          <form onSubmit={handleInvokeMcp} className="octo-card p-5 xl:col-span-6 space-y-3.5">
            <h2 className="text-base font-bold text-ink">Invoke MCP tool</h2>
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div>
                <label htmlFor="mcp-tool" className="octo-label">Tool</label>
                <select id="mcp-tool" className="octo-select font-mono text-xs" value={toolName} onChange={(e) => setToolName(e.target.value)}>
                  {(catalog?.tools ?? [{ name: 'octopai_bft_verify' }]).map((t) => (
                    <option key={t.name} value={t.name}>{t.name}</option>
                  ))}
                </select>
              </div>
              <div>
                <label htmlFor="mcp-thread" className="octo-label">MCP-Thread-Id</label>
                <input id="mcp-thread" className="octo-input font-mono text-xs" value={threadId} onChange={(e) => setThreadId(e.target.value)} />
              </div>
            </div>
            <div>
              <label htmlFor="mcp-args" className="octo-label">Arguments (JSON)</label>
              <textarea id="mcp-args" className="octo-textarea font-mono text-xs" rows={3} value={toolArgs} onChange={(e) => setToolArgs(e.target.value)} />
            </div>
            <button type="submit" className="octo-btn octo-btn-primary" disabled={!canAgent}>
              <Play className="h-4 w-4" />
              Invoke Tool
            </button>
            {!canAgent ? (
              <p className="text-[11px] text-muted">Requires agent, operator, or admin role.</p>
            ) : null}
            {mcpOut ? (
              <div className="space-y-2 pt-2">
                <div className="flex flex-wrap gap-1.5">
                  {mcpOut.protocolVersion ? <StatusPill tone="info">v{mcpOut.protocolVersion}</StatusPill> : null}
                  {mcpOut.echoedThreadId ? <StatusPill tone="neutral">Thread: {mcpOut.echoedThreadId}</StatusPill> : null}
                </div>
                <JsonBlock data={mcpOut.result} />
              </div>
            ) : null}
          </form>

          <div className="xl:col-span-6 space-y-4">
            <section className="octo-card p-5 space-y-3">
              <h2 className="text-base font-bold text-ink">Built-in catalog</h2>
              {loadingMcp && !catalog ? (
                <LoadingBlock label="Loading MCP catalog…" />
              ) : (
                <>
                  <div className="flex flex-wrap gap-2 text-xs">
                    <StatusPill tone="info">{pluralize(catalog?.tools.length ?? 0, 'tool')}</StatusPill>
                    <StatusPill tone="neutral">{pluralize(catalog?.resources.length ?? 0, 'resource')}</StatusPill>
                    <StatusPill tone="neutral">{pluralize(catalog?.prompts.length ?? 0, 'prompt')}</StatusPill>
                  </div>
                  <div className="space-y-1.5 max-h-60 overflow-y-auto">
                    {(catalog?.tools ?? []).map((t) => (
                      <button
                        key={t.name}
                        type="button"
                        onClick={() => setToolName(t.name)}
                        className="octo-inset w-full text-left p-2.5 text-xs hover:border-[var(--border-strong)]"
                      >
                        <div className="font-mono font-bold text-ink">{t.name}</div>
                        {t.description ? <div className="text-muted mt-0.5">{t.description}</div> : null}
                      </button>
                    ))}
                  </div>
                </>
              )}
            </section>

            <section className="octo-card p-5 space-y-3">
              <h3 className="text-sm font-bold text-ink">External MCP servers</h3>
              {externalServers.length === 0 ? (
                <p className="text-xs text-muted">No external MCP servers registered.</p>
              ) : (
                <ul className="space-y-1.5 text-xs">
                  {externalServers.map((s) => (
                    <li key={s.id} className="octo-inset px-3 py-2 flex justify-between gap-2">
                      <span className="font-semibold text-ink">{s.name}</span>
                      <span className="font-mono text-muted truncate">{s.url}</span>
                    </li>
                  ))}
                </ul>
              )}
              {isAdmin ? (
                <form onSubmit={handleRegisterMcp} className="grid grid-cols-1 gap-2 sm:grid-cols-5 pt-1">
                  <input className="octo-input sm:col-span-2" placeholder="Name" aria-label="MCP server name" value={srvName} onChange={(e) => setSrvName(e.target.value)} />
                  <input className="octo-input sm:col-span-2 font-mono text-xs" placeholder="https://example.org/mcp" aria-label="MCP server URL" value={srvUrl} onChange={(e) => setSrvUrl(e.target.value)} />
                  <button type="submit" className="octo-btn octo-btn-teal">
                    <Plus className="h-3.5 w-3.5" />
                    Add
                  </button>
                </form>
              ) : null}
            </section>
          </div>
        </div>
      ) : null}

      {/* A2A & Peers */}
      {tab === 'a2a' ? (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-12" {...tabPanelProps('protocols', 'a2a')}>
          <div className="xl:col-span-6 space-y-4">
            <form onSubmit={handleSendA2a} className="octo-card p-5 space-y-3">
              <h2 className="text-base font-bold text-ink">Send A2A message</h2>
              <textarea
                className="octo-textarea"
                rows={3}
                aria-label="A2A message text"
                value={a2aText}
                onChange={(e) => setA2aText(e.target.value)}
              />
              <button type="submit" className="octo-btn octo-btn-primary" disabled={!canAgent}>
                <Send className="h-4 w-4" />
                Send message/send
              </button>
              {!canAgent ? (
                <p className="text-[11px] text-muted">Requires agent, operator, or admin role.</p>
              ) : null}
              {a2aOut ? <JsonBlock data={a2aOut} /> : null}
            </form>

            <section className="octo-card p-5 space-y-3">
              <h2 className="text-base font-bold text-ink">Federated peers</h2>
              {isAdmin ? (
                <form onSubmit={handleAddPeer} className="grid grid-cols-1 gap-2 sm:grid-cols-5">
                  <input className="octo-input sm:col-span-2" placeholder="Peer name" aria-label="Peer name" value={peerName} onChange={(e) => setPeerName(e.target.value)} />
                  <input className="octo-input sm:col-span-2 font-mono text-xs" placeholder="https://peer.example:8443" aria-label="Peer URL" value={peerUrl} onChange={(e) => setPeerUrl(e.target.value)} />
                  <button type="submit" className="octo-btn octo-btn-teal">Add</button>
                </form>
              ) : null}
              {loadingA2a && peers.length === 0 && !peersError ? (
                <LoadingBlock label="Loading federated peers…" />
              ) : peersError ? (
                <ErrorBanner
                  title="Could not load peers"
                  message={peersError}
                  onRetry={() => void loadA2a()}
                />
              ) : peers.length === 0 ? (
                <p className="text-xs text-muted">No federated peers configured yet.</p>
              ) : (
                <div className="space-y-2">
                  {peers.map((p) => (
                    <div key={p.id} className="octo-inset p-3 flex items-center justify-between gap-2 text-xs">
                      <div className="min-w-0">
                        <div className="font-bold text-ink">{p.name}</div>
                        <div className="font-mono text-muted truncate">
                          {p.url}
                          {typeof (p.last_latency_ms ?? p.latency_ms) === 'number'
                            ? ` · ${formatMs(p.last_latency_ms ?? p.latency_ms)}`
                            : ''}
                        </div>
                      </div>
                      <div className="flex items-center gap-2 shrink-0">
                        <StatusPill
                          tone={
                            p.status === 'online' || p.status === 'healthy'
                              ? 'good'
                              : p.status === 'unreachable'
                                ? 'bad'
                                : 'neutral'
                          }
                        >
                          {p.status || 'Unprobed'}
                        </StatusPill>
                        <button type="button" className="octo-btn octo-btn-sm" disabled={!isOperator} onClick={() => void handleProbePeer(p)}>
                          <RefreshCw className="h-3 w-3" />
                          Probe
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              )}
            </section>
          </div>

          <section className="octo-card p-5 xl:col-span-6 space-y-3">
            <h2 className="text-base font-bold text-ink">Live Agent Card</h2>
            <p className="text-xs font-mono text-muted">GET /.well-known/agent-card.json</p>
            {loadingA2a && !agentCard ? (
              <LoadingBlock label="Loading agent card…" />
            ) : agentCard ? (
              <JsonBlock data={agentCard} maxHeightClass="max-h-[460px]" />
            ) : (
              <EmptyState compact title="Agent card unavailable" description="Could not read the node's A2A discovery card." />
            )}
          </section>
        </div>
      ) : null}

      {/* Mesh Pub/Sub */}
      {tab === 'mesh' ? (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-12" {...tabPanelProps('protocols', 'mesh')}>
          <form onSubmit={handlePublishMesh} className="octo-card p-5 xl:col-span-5 space-y-3 h-fit">
            <h2 className="text-base font-bold text-ink">Publish mesh event</h2>
            <div>
              <label htmlFor="mesh-key" className="octo-label">Key expression</label>
              <input id="mesh-key" className="octo-input font-mono text-xs" value={pubKey} onChange={(e) => setPubKey(e.target.value)} />
            </div>
            <div>
              <label htmlFor="mesh-payload" className="octo-label">JSON payload</label>
              <textarea id="mesh-payload" className="octo-textarea font-mono text-xs" rows={4} value={pubPayload} onChange={(e) => setPubPayload(e.target.value)} />
            </div>
            <button type="submit" className="octo-btn octo-btn-primary w-full" disabled={!isOperator}>
              <Radio className="h-4 w-4" />
              Publish Event
            </button>
            {!isOperator ? (
              <p className="text-[11px] text-muted">Requires operator or admin role.</p>
            ) : null}
          </form>

          <section className="octo-card p-5 xl:col-span-7 space-y-3">
            <div className="flex flex-wrap items-center gap-2">
              <input
                className="octo-input font-mono text-xs flex-1"
                value={keyFilter}
                onChange={(e) => setKeyFilter(e.target.value)}
                aria-label="Filter key expression"
                placeholder="octopai/**"
              />
              <button type="button" className="octo-btn octo-btn-sm" onClick={() => void loadMesh(keyFilter)}>
                <RefreshCw className="h-3.5 w-3.5" />
                Refresh
              </button>
            </div>
            {(mesh?.topics ?? []).length > 0 ? (
              <div className="flex flex-wrap gap-1.5">
                {mesh?.topics.map((t) => (
                  <button key={t.key_expr} type="button" onClick={() => setKeyFilter(t.key_expr)} className="octo-pill font-mono">
                    {t.key_expr} ({t.count})
                  </button>
                ))}
              </div>
            ) : null}
            {loadingMesh && !mesh ? (
              <LoadingBlock label="Loading mesh events…" />
            ) : !mesh || mesh.events.length === 0 ? (
              <EmptyState compact title="No mesh events yet" description="Publish a JSON event on the left using a Zenoh-style key expression." />
            ) : (
              <div className="space-y-2 max-h-96 overflow-y-auto">
                {mesh.events.map((ev) => (
                  <div key={ev.id} className="octo-inset p-3 text-xs space-y-1">
                    <div className="flex justify-between gap-2">
                      <span className="font-mono font-bold text-teal">{ev.key_expr}</span>
                      <span className="text-muted">{formatDateTime(ev.created_at)}</span>
                    </div>
                    <pre className="font-mono text-[11px] text-secondary whitespace-pre-wrap break-words">
                      {JSON.stringify(ev.payload)}
                    </pre>
                  </div>
                ))}
              </div>
            )}
          </section>
        </div>
      ) : null}

      {/* Direct Links */}
      {tab === 'links' ? (
        <section className="octo-card p-5 space-y-4" {...tabPanelProps('protocols', 'links')}>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-base font-bold text-ink">Direct radio &amp; local links</h2>
              <p className="text-xs text-muted">
                Encrypted links to enrolled devices over UDP or serial, without a central broker.
              </p>
            </div>
            <button type="button" className="octo-btn octo-btn-sm" onClick={() => void loadLinks()}>
              <RefreshCw className="h-3.5 w-3.5" />
              Refresh
            </button>
          </div>

          {loadingLinks && !links && !linksError ? (
            <LoadingBlock label="Loading direct link status…" />
          ) : linksError ? (
            <ErrorBanner
              title="Could not load direct links"
              message={linksError}
              onRetry={() => void loadLinks()}
            />
          ) : !links || !links.enabled ? (
            <EmptyState
              compact
              title="Direct links are disabled"
              description="Links need key files, certificates, and at least one UDP or serial entry in the [links] section of your node TOML file. See docs/RADIO_LINKS.md."
            />
          ) : (
            <div className="space-y-4 text-xs">
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                <div className="octo-inset p-3 space-y-1">
                  <div className="text-muted">Status</div>
                  <div>
                    <StatusPill tone="good">Enabled</StatusPill>
                  </div>
                </div>
                <div className="octo-inset p-3 space-y-1">
                  <div className="text-muted">Local device</div>
                  <div className="font-semibold text-ink">
                    {links.device?.name || 'Unnamed device'}
                  </div>
                  {links.device?.id ? (
                    <div className="font-mono text-[11px] text-muted truncate">{links.device.id}</div>
                  ) : null}
                </div>
                <div className="octo-inset p-3 space-y-1">
                  <div className="text-muted">Forwarded topics</div>
                  <div className="font-mono text-ink">
                    {(links.key_exprs ?? []).length > 0 ? links.key_exprs?.join(', ') : 'None'}
                  </div>
                </div>
              </div>

              {links.events ? (
                <div className="grid grid-cols-2 gap-2 sm:grid-cols-6 text-center">
                  <div className="octo-inset p-2.5">
                    <div className="text-muted">Delivered</div>
                    <div className="font-mono font-bold text-ink mt-0.5">{links.events.delivered}</div>
                  </div>
                  <div className="octo-inset p-2.5">
                    <div className="text-muted">Received</div>
                    <div className="font-mono font-bold text-ink mt-0.5">{links.events.received}</div>
                  </div>
                  <div className="octo-inset p-2.5">
                    <div className="text-muted">Undelivered</div>
                    <div className="font-mono font-bold text-ink mt-0.5">{links.events.undelivered}</div>
                  </div>
                  <div className="octo-inset p-2.5">
                    <div className="text-muted">Missed</div>
                    <div className="font-mono font-bold text-ink mt-0.5">{links.events.missed}</div>
                  </div>
                  <div className="octo-inset p-2.5">
                    <div className="text-muted">Too large</div>
                    <div className="font-mono font-bold text-ink mt-0.5">{links.events.too_large}</div>
                  </div>
                  <div className="octo-inset p-2.5">
                    <div className="text-muted">Refused</div>
                    <div className="font-mono font-bold text-ink mt-0.5">{links.events.refused}</div>
                  </div>
                </div>
              ) : null}

              {(links.peers ?? []).length === 0 ? (
                <p className="text-xs text-muted">No direct peers are connected yet.</p>
              ) : (
                <div className="octo-table-wrap">
                  <table className="octo-table">
                    <thead>
                      <tr>
                        <th>Peer</th>
                        <th>Role</th>
                        <th>State</th>
                        <th>Transports</th>
                      </tr>
                    </thead>
                    <tbody>
                      {(links.peers ?? []).map((p) => (
                        <tr key={p.id}>
                          <td>
                            <div className="font-semibold text-ink">{p.name}</div>
                            <div className="font-mono text-[11px] text-muted">{p.id}</div>
                          </td>
                          <td><StatusPill tone="neutral">{p.role}</StatusPill></td>
                          <td>
                            <StatusPill tone={p.connected ? 'good' : 'warn'}>
                              {p.connected ? (p.via_relay ? 'Connected via relay' : 'Connected') : 'Offline'}
                            </StatusPill>
                          </td>
                          <td className="font-mono text-[11px]">
                            {p.links.length === 0
                              ? '—'
                              : p.links
                                  .map(
                                    (l) =>
                                      `${l.link} (${l.up ? 'up' : 'down'}${
                                        typeof l.round_trip_ms === 'number'
                                          ? `, ${formatMs(l.round_trip_ms)}`
                                          : ''
                                      })`,
                                  )
                                  .join(' · ')}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}
        </section>
      ) : null}

      {/* Voice Loop */}
      {tab === 'voice' ? (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-12" {...tabPanelProps('protocols', 'voice')}>
          <section className="octo-card p-5 xl:col-span-5 flex flex-col items-center justify-center gap-4">
            <h2 className="text-base font-bold text-ink self-start">300 ms stopwatch budget</h2>
            <svg viewBox="0 0 200 200" className="w-52 h-52" role="img" aria-label="300 millisecond voice loop budget ring">
              <circle cx={100} cy={100} r={ringR} fill="none" stroke="var(--border-strong)" strokeWidth={12} />
              <circle
                cx={100}
                cy={100}
                r={ringR}
                fill="none"
                stroke={
                  totalVoiceMs === null
                    ? 'var(--teal)'
                    : totalVoiceMs <= voiceBudget
                      ? 'var(--kelp)'
                      : 'var(--rose)'
                }
                strokeWidth={12}
                strokeLinecap="round"
                strokeDasharray={ringCirc}
                strokeDashoffset={ringCirc * (1 - voiceFillPct / 100)}
                transform="rotate(-90 100 100)"
              />
              <text
                x={100}
                y={96}
                textAnchor="middle"
                fontSize="22"
                fontWeight="800"
                fill="var(--ink)"
                className="font-mono"
              >
                {totalVoiceMs !== null ? formatMs(totalVoiceMs) : 'No runs'}
              </text>
              <text x={100} y={116} textAnchor="middle" fontSize="10.5" fill="var(--ink-muted)">
                of {voiceBudget} ms budget
              </text>
            </svg>
            <div className="grid grid-cols-3 gap-2 w-full text-center text-xs">
              <div className="octo-inset p-2.5">
                <div className="text-muted">STT ({voiceSttBudget} ms)</div>
                <div className="font-mono font-bold text-ink mt-0.5">{formatMs(voiceSttMs, '—')}</div>
              </div>
              <div className="octo-inset p-2.5">
                <div className="text-muted">Reason ({voiceReasonBudget} ms)</div>
                <div className="font-mono font-bold text-ink mt-0.5">{formatMs(voiceReasonMs, '—')}</div>
              </div>
              <div className="octo-inset p-2.5">
                <div className="text-muted">TTS ({voiceTtsBudget} ms)</div>
                <div className="font-mono font-bold text-ink mt-0.5">{formatMs(voiceTtsMs, '—')}</div>
              </div>
            </div>
            {totalVoiceMs !== null ? (
              <StatusPill tone={latencyTone(totalVoiceMs, voiceBudget)}>
                {totalVoiceMs <= voiceBudget
                  ? `Within ${voiceBudget} ms budget`
                  : `Over ${voiceBudget} ms budget`}
              </StatusPill>
            ) : null}
          </section>

          <section className="octo-card p-5 xl:col-span-7 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-base font-bold text-ink">Live turn & PCM probe</h2>
              <button type="button" className="octo-btn octo-btn-sm" onClick={toggleVoiceWs}>
                {wsState === 'open' ? <WifiOff className="h-3.5 w-3.5" /> : <Wifi className="h-3.5 w-3.5" />}
                {wsState === 'open' ? 'Disconnect WS' : wsState === 'connecting' ? 'Connecting…' : 'Connect WebSocket'}
              </button>
            </div>

            <div>
              <label htmlFor="voice-transcript" className="octo-label">Transcript</label>
              <textarea id="voice-transcript" className="octo-textarea" rows={2} value={transcript} onChange={(e) => setTranscript(e.target.value)} />
            </div>

            <div className="flex flex-wrap items-end gap-3">
              <div className="w-48">
                <label htmlFor="voice-stt" className="octo-label">Reported STT (ms, optional)</label>
                <input id="voice-stt" className="octo-input font-mono" placeholder="e.g. 92" value={sttMsInput} onChange={(e) => setSttMsInput(e.target.value)} />
              </div>
              <button type="button" className="octo-btn octo-btn-primary" disabled={!isOperator} onClick={() => void handleVoiceHttpProbe()}>
                <Play className="h-4 w-4" />
                HTTP Probe
              </button>
              <button type="button" className="octo-btn octo-btn-teal" disabled={wsState !== 'open' || !isOperator} onClick={sendWsTurn}>
                Send WS Turn
              </button>
              <button type="button" className="octo-btn" disabled={wsState !== 'open'} onClick={sendWsPcm}>
                Send PCM Frame
              </button>
              {speechSupported ? (
                <button type="button" className="octo-btn" disabled={listening} onClick={startSpeech}>
                  <Mic className="h-4 w-4" />
                  {listening ? 'Listening…' : 'Speak'}
                </button>
              ) : (
                <span className="text-xs text-muted">Browser speech input unavailable</span>
              )}
            </div>
            {!isOperator ? (
              <p className="text-[11px] text-muted">HTTP probe and WebSocket turns require operator or admin role.</p>
            ) : null}

            {voiceRes?.reply || voiceRes?.output_text || voiceRes?.selected_arm_name ? (
              <div className="octo-inset p-3 text-xs text-ink space-y-1">
                {voiceRes.selected_arm_name ? (
                  <div className="font-mono text-muted">
                    Routed to <span className="text-ink font-semibold">{voiceRes.selected_arm_name}</span>
                    {voiceRes.inferred_capability ? ` · ${voiceRes.inferred_capability}` : ''}
                  </div>
                ) : null}
                {voiceRes.reply || voiceRes.output_text ? (
                  <div>{voiceRes.reply ?? voiceRes.output_text}</div>
                ) : null}
              </div>
            ) : null}

            {wsMessages.length > 0 ? (
              <div className="space-y-1.5">
                <div className="text-xs font-semibold text-muted">WebSocket frames received</div>
                <JsonBlock data={wsMessages} maxHeightClass="max-h-56" />
              </div>
            ) : null}
          </section>
        </div>
      ) : null}
    </div>
  );
}
