// OctopAI v2.0.0 — Settings View: Providers, API Keys, Account, Users, Audit & About
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import { BookOpen, KeyRound, Plus, Shield, Trash2, UserX } from 'lucide-react';
import { ConfirmModal } from '../components/Modal';
import {
  CopyButton,
  EmptyState,
  ErrorBanner,
  LoadingBlock,
  PasswordMeter,
  StatusPill,
  TabList,
  tabPanelProps,
  type TabDef,
} from '../components/Primitives';
import type { NotifyFn } from '../components/ToastHost';
import { api, errorMessage } from '../lib/api';
import {
  assignableApiKeyRoles,
  formatDateTime,
  hasRole,
  parseKexToUkex,
} from '../lib/format';
import { PROVIDER_KINDS } from '../lib/presets';
import type {
  ApiKeyRecord,
  ArmBriefResponse,
  ArmSummary,
  AuditEntry,
  ModelCallRecord,
  ModelPrice,
  NodeStatus,
  ProviderKind,
  ProviderRecord,
  ReviewerStat,
  UserProfile,
  UserRole,
} from '../lib/types';

interface SettingsViewProps {
  user: UserProfile;
  status: NodeStatus | null;
  onRefreshAll: () => Promise<void> | void;
  notify: NotifyFn;
}

type SettingsTab = 'providers' | 'keys' | 'quality' | 'account' | 'admin' | 'about';

const SETTINGS_TABS: ReadonlyArray<TabDef<SettingsTab>> = [
  { id: 'providers', label: 'Providers' },
  { id: 'keys', label: 'API Keys' },
  { id: 'quality', label: 'Quality & Costs' },
  { id: 'account', label: 'Account & Arms' },
  { id: 'admin', label: 'Users & Audit' },
  { id: 'about', label: 'About' },
];

const DEFAULT_WORKSPACE_ID = 'ws_default';

/** What could not be loaded on the Quality & Costs tab, and why. */
type QualityErrors = Partial<Record<'prices' | 'calls' | 'stats' | 'arms' | 'providers', string>>;

export function SettingsView({ user, status, onRefreshAll, notify }: SettingsViewProps) {
  const [tab, setTab] = useState<SettingsTab>('providers');
  const [errMsg, setErrMsg] = useState<string | null>(null);

  const isAdmin = hasRole(user.role, 'admin');
  const isDefaultWorkspace = user.workspace_id === DEFAULT_WORKSPACE_ID;

  // One write at a time: a second click or Enter while a request is in flight is ignored, so a
  // double-click cannot create two API keys or send a delete twice.
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const beginBusy = (): boolean => {
    if (busyRef.current) return false;
    busyRef.current = true;
    setBusy(true);
    return true;
  };
  const endBusy = () => {
    busyRef.current = false;
    setBusy(false);
  };

  // Providers
  const [providers, setProviders] = useState<ProviderRecord[]>([]);
  const [loadingProviders, setLoadingProviders] = useState(true);
  const [pName, setPName] = useState('');
  const [pKind, setPKind] = useState<ProviderKind>('openai_compat');
  const [pUrl, setPUrl] = useState(PROVIDER_KINDS[0].placeholderUrl);
  const [pModel, setPModel] = useState(PROVIDER_KINDS[0].placeholderModel);
  const [pKey, setPKey] = useState('');
  const [deleteProv, setDeleteProv] = useState<ProviderRecord | null>(null);

  // API keys
  const [keys, setKeys] = useState<ApiKeyRecord[]>([]);
  const [loadingKeys, setLoadingKeys] = useState(false);
  const [kLabel, setKLabel] = useState('');
  const allowedRoles = assignableApiKeyRoles(user.role);
  const [kRole, setKRole] = useState<UserRole>(
    allowedRoles.includes('agent') ? 'agent' : 'viewer',
  );
  const [freshKey, setFreshKey] = useState<string | null>(null);
  const [revokeKey, setRevokeKey] = useState<ApiKeyRecord | null>(null);

  // Quality & Costs
  const [loadingQuality, setLoadingQuality] = useState(false);
  const [modelPrices, setModelPrices] = useState<ModelPrice[]>([]);
  const [modelCalls, setModelCalls] = useState<ModelCallRecord[]>([]);
  const [reviewStats, setReviewStats] = useState<ReviewerStat[]>([]);
  const [qualityArms, setQualityArms] = useState<ArmSummary[]>([]);
  const [qualityErrors, setQualityErrors] = useState<QualityErrors>({});
  const [selectedArmId, setSelectedArmId] = useState('');
  // Arm whose brief and default model are in the forms. Empty while they load or after a failure.
  const [briefArmId, setBriefArmId] = useState('');
  const [briefError, setBriefError] = useState<string | null>(null);
  const briefSeqRef = useRef(0);
  const [armBrief, setArmBrief] = useState<ArmBriefResponse | null>(null);
  const [briefPurpose, setBriefPurpose] = useState('');
  const [briefRefuse, setBriefRefuse] = useState('');
  const [briefGoodResult, setBriefGoodResult] = useState('');
  const [armDefProviderId, setArmDefProviderId] = useState('');
  const [armDefModel, setArmDefModel] = useState('');
  const [priceModel, setPriceModel] = useState('');
  const [priceKind, setPriceKind] = useState<'' | 'openai_compat' | 'anthropic' | 'gemini'>('');
  const [priceIn, setPriceIn] = useState('');
  const [priceOut, setPriceOut] = useState('');
  const [priceNote, setPriceNote] = useState('');

  // Password & custom arm
  const [currPw, setCurrPw] = useState('');
  const [newPw, setNewPw] = useState('');
  const [armName, setArmName] = useState('');
  const [armEmoji, setArmEmoji] = useState('🐙');
  const [armRole, setArmRole] = useState('custom');
  const [armSpecialty, setArmSpecialty] = useState('');
  const [armAccent, setArmAccent] = useState('#14B8A6');
  const [armTier, setArmTier] = useState('edge');
  const [armCaps, setArmCaps] = useState('analyze, transform');
  const [armCostKex, setArmCostKex] = useState('0.0008');

  // Admin users & audit
  const [users, setUsers] = useState<UserProfile[]>([]);
  const [audit, setAudit] = useState<AuditEntry[]>([]);
  const [loadingAdmin, setLoadingAdmin] = useState(false);
  const [usersError, setUsersError] = useState<string | null>(null);
  const [auditError, setAuditError] = useState<string | null>(null);
  const [uName, setUName] = useState('');
  const [uDisplay, setUDisplay] = useState('');
  const [uPw, setUPw] = useState('');
  const [uRole, setURole] = useState<UserRole>('operator');
  const [deactivateUser, setDeactivateUser] = useState<UserProfile | null>(null);

  const loadProviders = useCallback(async () => {
    setLoadingProviders(true);
    try {
      setProviders(await api.listProviders());
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setLoadingProviders(false);
    }
  }, []);

  const loadKeys = useCallback(async () => {
    setLoadingKeys(true);
    try {
      setKeys(await api.listApiKeys());
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setLoadingKeys(false);
    }
  }, []);

  const loadArmBrief = useCallback(async (armId: string) => {
    if (!armId) return;
    // Clear the forms first, so one arm's text can never be saved to another.
    const seq = ++briefSeqRef.current;
    setBriefArmId('');
    setBriefError(null);
    setArmBrief(null);
    setBriefPurpose('');
    setBriefRefuse('');
    setBriefGoodResult('');
    setArmDefProviderId('');
    setArmDefModel('');
    try {
      const res = await api.getArmBrief(armId);
      if (seq !== briefSeqRef.current) return;
      setArmBrief(res);
      setBriefPurpose(res.current?.purpose ?? '');
      setBriefRefuse(res.current?.refuse ?? '');
      setBriefGoodResult(res.current?.good_result ?? '');
      setArmDefProviderId(res.model?.default_provider_id ?? '');
      setArmDefModel(res.model?.default_model ?? '');
      setBriefArmId(armId);
    } catch (err) {
      if (seq === briefSeqRef.current) setBriefError(errorMessage(err));
    }
  }, []);

  const loadQuality = useCallback(async () => {
    setLoadingQuality(true);
    try {
      const [pricesRes, callsRes, statsRes, armsRes, provRes] = await Promise.allSettled([
        api.listModelPrices(),
        api.listModelCalls({ limit: 25 }),
        api.getReviewStats(),
        api.getArms(),
        api.listProviders(),
      ]);
      const reason = (res: PromiseSettledResult<unknown>) =>
        res.status === 'rejected' ? errorMessage(res.reason) : undefined;
      setQualityErrors({
        prices: reason(pricesRes),
        calls: reason(callsRes),
        stats: reason(statsRes),
        arms: reason(armsRes),
        providers: reason(provRes),
      });
      if (pricesRes.status === 'fulfilled') setModelPrices(pricesRes.value.prices ?? []);
      if (callsRes.status === 'fulfilled') setModelCalls(callsRes.value.model_calls ?? []);
      if (statsRes.status === 'fulfilled') setReviewStats(statsRes.value.reviewers ?? []);
      if (provRes.status === 'fulfilled') setProviders(provRes.value);
      if (armsRes.status === 'fulfilled') {
        const list = armsRes.value.arms ?? [];
        setQualityArms(list);
        const firstId = list[0]?.id ?? '';
        setSelectedArmId((prev) => {
          const next = prev && list.some((a) => a.id === prev) ? prev : firstId;
          if (next) void loadArmBrief(next);
          return next;
        });
      }
    } finally {
      setLoadingQuality(false);
    }
  }, [loadArmBrief]);

  const loadAdmin = useCallback(async () => {
    if (!isAdmin) return;
    setLoadingAdmin(true);
    try {
      const [uRes, aRes] = await Promise.allSettled([api.listUsers(), api.getAudit()]);
      if (uRes.status === 'fulfilled') {
        setUsers(uRes.value);
        setUsersError(null);
      } else {
        setUsersError(errorMessage(uRes.reason, 'Could not load users.'));
      }
      if (aRes.status === 'fulfilled') {
        setAudit(aRes.value);
        setAuditError(null);
      } else {
        setAuditError(errorMessage(aRes.reason, 'Could not load audit log.'));
      }
    } finally {
      setLoadingAdmin(false);
    }
  }, [isAdmin]);

  useEffect(() => {
    setErrMsg(null);
    if (tab !== 'keys') setFreshKey(null);
    if (tab === 'providers') void loadProviders();
    if (tab === 'keys') void loadKeys();
    if (tab === 'quality') void loadQuality();
    if (tab === 'admin') void loadAdmin();
  }, [tab, loadProviders, loadKeys, loadQuality, loadAdmin]);

  const handleAddProvider = async (e: FormEvent) => {
    e.preventDefault();
    if (!pName.trim() || !pUrl.trim()) {
      setErrMsg('Enter a provider name and base URL.');
      return;
    }
    setErrMsg(null);
    const hasKey = pKey.trim().length > 0;
    if (!beginBusy()) return;
    try {
      await api.addProvider({
        name: pName.trim(),
        kind: pKind,
        base_url: pUrl.trim(),
        ...(pModel.trim() ? { model: pModel.trim() } : {}),
        ...(hasKey ? { api_key: pKey.trim() } : {}),
      });
      setPName('');
      setPKey('');
      notify({
        title: 'Provider saved',
        message: hasKey
          ? 'API key encrypted at rest with AES-256-GCM.'
          : 'Provider saved (no API key).',
        tone: 'good',
      });
      await loadProviders();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      endBusy();
    }
  };

  const handleCreateKey = async (e: FormEvent) => {
    e.preventDefault();
    if (!kLabel.trim()) {
      setErrMsg('Enter a label for the new API key.');
      return;
    }
    setErrMsg(null);
    if (!beginBusy()) return;
    try {
      const created = await api.createApiKey({ label: kLabel.trim(), role: kRole });
      setKLabel('');
      setFreshKey(created.key ?? null);
      notify({ title: 'API key created', message: 'Copy it now; it is only shown once.', tone: 'good' });
      await loadKeys();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      endBusy();
    }
  };

  const briefReady = selectedArmId !== '' && briefArmId === selectedArmId;
  const briefLocked = !isAdmin || !isDefaultWorkspace || !briefReady;

  const handleAddModelPrice = async (e: FormEvent) => {
    e.preventDefault();
    const inputRate = Number(priceIn);
    const outputRate = Number(priceOut);
    if (
      !priceModel.trim() ||
      !Number.isFinite(inputRate) ||
      inputRate < 0 ||
      !Number.isFinite(outputRate) ||
      outputRate < 0
    ) {
      setErrMsg('Enter a model name and non-negative USD per million token rates.');
      return;
    }
    // Number('') is 0, and a price of 0 means "free" to the daily spend limit.
    if (!priceIn.trim() || !priceOut.trim()) {
      setErrMsg('Enter both prices. Use 0 only for a model that is free.');
      return;
    }
    setErrMsg(null);
    if (!beginBusy()) return;
    try {
      await api.addModelPrice({
        model: priceModel.trim(),
        ...(priceKind ? { provider_kind: priceKind } : {}),
        input_usd_per_mtok: inputRate,
        output_usd_per_mtok: outputRate,
        ...(priceNote.trim() ? { note: priceNote.trim() } : {}),
      });
      setPriceModel('');
      setPriceIn('');
      setPriceOut('');
      setPriceNote('');
      notify({ title: 'Model price saved', tone: 'good' });
      await loadQuality();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      endBusy();
    }
  };

  const handleSaveArmBrief = async (e: FormEvent) => {
    e.preventDefault();
    if (!briefReady || !briefPurpose.trim()) {
      setErrMsg('Select an arm and enter its purpose before saving the brief.');
      return;
    }
    setErrMsg(null);
    if (!beginBusy()) return;
    try {
      await api.setArmBrief(selectedArmId, {
        purpose: briefPurpose.trim(),
        refuse: briefRefuse.trim(),
        good_result: briefGoodResult.trim(),
      });
      notify({ title: 'Arm brief updated', tone: 'good' });
      await loadArmBrief(selectedArmId);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      endBusy();
    }
  };

  const handleSaveArmModel = async (e: FormEvent) => {
    e.preventDefault();
    if (!briefReady) return;
    setErrMsg(null);
    if (!beginBusy()) return;
    try {
      await api.setArmModel(selectedArmId, {
        provider_id: armDefProviderId || null,
        model: armDefModel.trim() || null,
      });
      notify({ title: 'Arm default model updated', tone: 'good' });
      await loadArmBrief(selectedArmId);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      endBusy();
    }
  };

  const handleChangePassword = async (e: FormEvent) => {
    e.preventDefault();
    if (newPw.length < 12) {
      setErrMsg('New password must be at least 12 characters.');
      return;
    }
    setErrMsg(null);
    if (!beginBusy()) return;
    try {
      await api.changePassword({ current_password: currPw, new_password: newPw });
      setCurrPw('');
      setNewPw('');
      notify({
        title: 'Password updated',
        message: 'Other sessions were signed out and your API keys were revoked. Create new keys for anything that used them.',
        tone: 'good',
      });
      void loadKeys();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      endBusy();
    }
  };

  const handleCreateArm = async (e: FormEvent) => {
    e.preventDefault();
    const cost = parseKexToUkex(armCostKex);
    if (!armName.trim() || !cost) {
      setErrMsg('Enter an arm name and valid positive KEX base fee.');
      return;
    }
    setErrMsg(null);
    if (!beginBusy()) return;
    try {
      await api.createArm({
        name: armName.trim(),
        emoji: armEmoji.trim() || '🐙',
        role: armRole.trim() || 'custom',
        specialty: armSpecialty.trim() || 'Custom actor',
        accent: armAccent,
        tier: armTier,
        capabilities: armCaps.split(',').map((s) => s.trim()).filter(Boolean),
        base_cost_ukex: cost,
      });
      setArmName('');
      setArmSpecialty('');
      notify({ title: 'Custom arm registered', tone: 'good', sticker: 'routed' });
      await onRefreshAll();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      endBusy();
    }
  };

  const handleCreateUser = async (e: FormEvent) => {
    e.preventDefault();
    if (!uName.trim() || uPw.length < 12) {
      setErrMsg('Username and a 12+ character password are required.');
      return;
    }
    setErrMsg(null);
    if (!beginBusy()) return;
    try {
      await api.createUser({
        username: uName.trim(),
        display_name: uDisplay.trim() || uName.trim(),
        password: uPw,
        role: uRole,
      });
      setUName('');
      setUDisplay('');
      setUPw('');
      notify({ title: 'User created', tone: 'good' });
      await loadAdmin();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      endBusy();
    }
  };

  const kindMeta = PROVIDER_KINDS.find((k) => k.id === pKind) ?? PROVIDER_KINDS[0];

  return (
    <div className="space-y-5 octo-view-enter">
      <TabList
        idBase="settings"
        label="Settings sections"
        tabs={isAdmin ? SETTINGS_TABS : SETTINGS_TABS.filter((t) => t.id !== 'admin')}
        active={tab}
        onChange={setTab}
      />

      {errMsg ? <ErrorBanner message={errMsg} /> : null}

      {/* Providers */}
      {tab === 'providers' ? (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-12" {...tabPanelProps('settings', 'providers')}>
          <section className="octo-card p-5 xl:col-span-7 space-y-3">
            <h2 className="text-base font-bold text-ink">Model & storage providers</h2>
            <p className="text-xs text-muted">
              API keys are encrypted at rest with AES-256-GCM and are never returned by the server —
              only a masked suffix hint is shown.
            </p>
            {loadingProviders && providers.length === 0 ? (
              <LoadingBlock label="Loading providers…" />
            ) : !isDefaultWorkspace ? (
              <p role="note" className="octo-inset p-3 text-xs text-secondary">
                Providers added by the node admin can only be used from the default workspace, so
                none are listed here. Tasks you route from this workspace run on the built-in
                local kernel.
              </p>
            ) : providers.length === 0 ? (
              <EmptyState
                compact
                title="Not configured"
                description="OctopAI runs its deterministic local cognitive kernel by default. Add Ollama, llama.cpp, BitNet.cpp, mistral.rs, vLLM, OpenAI, Anthropic, Gemini, Qdrant, or Zenoh REST."
              />
            ) : (
              <div className="space-y-2">
                {providers.map((p) => (
                  <div key={p.id} className="octo-inset p-3.5 flex items-center justify-between gap-3 text-xs">
                    <div className="min-w-0 space-y-0.5">
                      <div className="flex items-center gap-2">
                        <span className="font-bold text-sm text-ink">{p.name}</span>
                        <StatusPill tone="info">{p.kind}</StatusPill>
                        {p.has_api_key ? (
                          <span className="font-mono text-muted">{p.key_hint || '••••'}</span>
                        ) : (
                          <span className="text-muted">No key</span>
                        )}
                      </div>
                      <div className="font-mono text-muted truncate">
                        {p.base_url}
                        {p.model ? ` · ${p.model}` : ''}
                      </div>
                    </div>
                    {isAdmin ? (
                      <button
                        type="button"
                        className="octo-btn octo-btn-danger octo-btn-sm"
                        onClick={() => setDeleteProv(p)}
                        aria-label={`Remove ${p.name}`}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    ) : null}
                  </div>
                ))}
              </div>
            )}
          </section>

          <form onSubmit={handleAddProvider} className="octo-card p-5 xl:col-span-5 space-y-3 h-fit">
            <h2 className="text-base font-bold text-ink">Add provider</h2>
            <div>
              <label htmlFor="prov-kind" className="octo-label">Adapter</label>
              <select
                id="prov-kind"
                className="octo-select"
                value={pKind}
                disabled={!isAdmin}
                onChange={(e) => {
                  const next = e.target.value as ProviderKind;
                  setPKind(next);
                  const meta = PROVIDER_KINDS.find((k) => k.id === next);
                  if (meta) {
                    setPUrl(meta.placeholderUrl);
                    setPModel(meta.placeholderModel);
                  }
                }}
              >
                {PROVIDER_KINDS.map((k) => (
                  <option key={k.id} value={k.id}>{k.label}</option>
                ))}
              </select>
              <p className="mt-1 text-[11px] text-muted">{kindMeta.hint}</p>
            </div>
            <div>
              <label htmlFor="prov-name" className="octo-label">Name</label>
              <input id="prov-name" className="octo-input" disabled={!isAdmin} value={pName} onChange={(e) => setPName(e.target.value)} placeholder="e.g. Local Ollama" />
            </div>
            <div>
              <label htmlFor="prov-url" className="octo-label">Base URL</label>
              <input id="prov-url" className="octo-input font-mono text-xs" disabled={!isAdmin} value={pUrl} onChange={(e) => setPUrl(e.target.value)} />
            </div>
            <div>
              <label htmlFor="prov-model" className="octo-label">
                {pKind === 'openai_compat' || pKind === 'anthropic' || pKind === 'gemini'
                  ? 'Model (needed to run tasks)'
                  : 'Collection (optional)'}
              </label>
              <input id="prov-model" className="octo-input font-mono text-xs" disabled={!isAdmin} value={pModel} onChange={(e) => setPModel(e.target.value)} />
            </div>
            <div>
              <label htmlFor="prov-key" className="octo-label">API key (optional, stored encrypted)</label>
              <input id="prov-key" type="password" autoComplete="off" className="octo-input font-mono text-xs" disabled={!isAdmin} value={pKey} onChange={(e) => setPKey(e.target.value)} />
            </div>
            <button type="submit" className="octo-btn octo-btn-primary w-full" disabled={!isAdmin || busy}>
              <Plus className="h-4 w-4" />
              Save Provider
            </button>
            {!isAdmin ? <p className="text-[11px] text-muted">Only admins can manage providers.</p> : null}
          </form>
        </div>
      ) : null}

      {/* API Keys */}
      {tab === 'keys' ? (
        <div className="space-y-4" {...tabPanelProps('settings', 'keys')}>
          {freshKey ? (
            <div className="octo-card p-4 border-[var(--teal)] space-y-2 text-xs">
              <div className="font-bold text-ink">Copy your new API key now (shown once)</div>
              <div className="flex items-center gap-2">
                <code className="octo-inset flex-1 px-3 py-2 font-mono text-ink break-all">{freshKey}</code>
                <CopyButton text={freshKey} label="Copy key" />
                <button type="button" className="octo-btn octo-btn-sm" onClick={() => setFreshKey(null)}>
                  Hide
                </button>
              </div>
            </div>
          ) : null}

          <form onSubmit={handleCreateKey} className="octo-card p-5 flex flex-wrap items-end gap-3">
            <div className="flex-1 min-w-[200px]">
              <label htmlFor="key-label" className="octo-label">Key label</label>
              <input id="key-label" className="octo-input" value={kLabel} onChange={(e) => setKLabel(e.target.value)} placeholder="e.g. CI MCP client" />
            </div>
            <div className="w-40">
              <label htmlFor="key-role" className="octo-label">Role</label>
              <select id="key-role" className="octo-select" value={kRole} onChange={(e) => setKRole(e.target.value as UserRole)}>
                {allowedRoles.map((r) => (
                  <option key={r} value={r}>{r}</option>
                ))}
              </select>
            </div>
            <button type="submit" className="octo-btn octo-btn-primary" disabled={busy}>
              <KeyRound className="h-4 w-4" />
              Create API Key
            </button>
          </form>

          <section className="octo-card p-5 space-y-3">
            <h2 className="text-base font-bold text-ink">Active & revoked keys</h2>
            {loadingKeys && keys.length === 0 ? (
              <LoadingBlock label="Loading API keys…" />
            ) : keys.length === 0 ? (
              <EmptyState compact title="No API keys yet" description="Create a BLAKE3-hashed Bearer key for stateless MCP, A2A, or CLI clients." />
            ) : (
              <div className="octo-table-wrap">
                <table className="octo-table">
                  <thead>
                    <tr>
                      <th>Label</th>
                      <th>Prefix</th>
                      <th>Role</th>
                      <th>Created</th>
                      <th>Status</th>
                      <th scope="col"><span className="sr-only">Actions</span></th>
                    </tr>
                  </thead>
                  <tbody>
                    {keys.map((k) => {
                      const revoked = Boolean(k.revoked || k.revoked_at);
                      return (
                        <tr key={k.id}>
                          <td className="font-semibold text-ink">{k.label}</td>
                          <td className="font-mono text-xs">{k.prefix}…</td>
                          <td><StatusPill tone="neutral">{k.role}</StatusPill></td>
                          <td className="text-xs text-muted">{formatDateTime(k.created_at)}</td>
                          <td><StatusPill tone={revoked ? 'bad' : 'good'}>{revoked ? 'Revoked' : 'Active'}</StatusPill></td>
                          <td className="text-right">
                            {!revoked ? (
                              <button type="button" className="octo-btn octo-btn-danger octo-btn-sm" onClick={() => setRevokeKey(k)}>
                                Revoke
                              </button>
                            ) : null}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        </div>
      ) : null}

      {/* Quality & Costs */}
      {tab === 'quality' ? (
        <div className="space-y-5" {...tabPanelProps('settings', 'quality')}>
          {loadingQuality && modelPrices.length === 0 && modelCalls.length === 0 && qualityArms.length === 0 ? (
            <LoadingBlock label="Loading quality, pricing, and arm brief data…" />
          ) : (
            <>
              <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
                <section className="octo-card p-5 xl:col-span-7 space-y-3">
                  <h2 className="text-base font-bold text-ink">Model pricing table</h2>
                  <p className="text-xs text-muted">
                    Dated USD rates per million input and output tokens used to compute real external provider costs.
                  </p>
                  {qualityErrors.prices ? (
                    <ErrorBanner title="Could not load model prices" message={qualityErrors.prices} onRetry={() => void loadQuality()} />
                  ) : null}
                  {modelPrices.length === 0 ? qualityErrors.prices ? null : (
                    <EmptyState compact title="No model prices configured" description="Add dated token prices on the right so external provider calls calculate real USD cost." />
                  ) : (
                    <div className="octo-table-wrap">
                      <table className="octo-table">
                        <thead>
                          <tr>
                            <th>Model</th>
                            <th>Adapter</th>
                            <th>Input / 1M</th>
                            <th>Output / 1M</th>
                            <th>Effective</th>
                          </tr>
                        </thead>
                        <tbody>
                          {modelPrices.map((mp) => (
                            <tr key={mp.id}>
                              <td className="font-mono text-xs font-semibold text-ink">{mp.model}</td>
                              <td className="text-xs text-muted">{mp.provider_kind || 'any'}</td>
                              <td className="font-mono text-xs tabular">${(mp.input_usd_micros_per_mtok / 1_000_000).toFixed(4)}</td>
                              <td className="font-mono text-xs tabular">${(mp.output_usd_micros_per_mtok / 1_000_000).toFixed(4)}</td>
                              <td className="text-xs text-muted whitespace-nowrap">{formatDateTime(mp.effective_from)}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}
                </section>

                <form onSubmit={handleAddModelPrice} className="octo-card p-5 xl:col-span-5 space-y-3 h-fit">
                  <h2 className="text-base font-bold text-ink">Add model price</h2>
                  <div>
                    <label htmlFor="mp-model" className="octo-label">Model name</label>
                    <input id="mp-model" className="octo-input font-mono text-xs" disabled={!isAdmin || !isDefaultWorkspace} value={priceModel} onChange={(e) => setPriceModel(e.target.value)} placeholder="e.g. gpt-4o-mini" />
                  </div>
                  <div>
                    <label htmlFor="mp-kind" className="octo-label">Adapter (optional)</label>
                    <select id="mp-kind" className="octo-select" disabled={!isAdmin || !isDefaultWorkspace} value={priceKind} onChange={(e) => setPriceKind(e.target.value as '' | 'openai_compat' | 'anthropic' | 'gemini')}>
                      <option value="">Any adapter</option>
                      <option value="openai_compat">openai_compat</option>
                      <option value="anthropic">anthropic</option>
                      <option value="gemini">gemini</option>
                    </select>
                  </div>
                  <div className="grid grid-cols-2 gap-3">
                    <div>
                      <label htmlFor="mp-in" className="octo-label">Input USD / 1M tok</label>
                      <input id="mp-in" className="octo-input font-mono text-xs" disabled={!isAdmin || !isDefaultWorkspace} value={priceIn} onChange={(e) => setPriceIn(e.target.value)} placeholder="0.15" />
                    </div>
                    <div>
                      <label htmlFor="mp-out" className="octo-label">Output USD / 1M tok</label>
                      <input id="mp-out" className="octo-input font-mono text-xs" disabled={!isAdmin || !isDefaultWorkspace} value={priceOut} onChange={(e) => setPriceOut(e.target.value)} placeholder="0.60" />
                    </div>
                  </div>
                  <div>
                    <label htmlFor="mp-note" className="octo-label">Note (optional)</label>
                    <input id="mp-note" className="octo-input text-xs" disabled={!isAdmin || !isDefaultWorkspace} value={priceNote} onChange={(e) => setPriceNote(e.target.value)} placeholder="e.g. Q4 provider rate card" />
                  </div>
                  <button type="submit" className="octo-btn octo-btn-primary w-full" disabled={!isAdmin || !isDefaultWorkspace || busy}>
                    Save Model Price
                  </button>
                  {!isAdmin || !isDefaultWorkspace ? (
                    <p className="text-[11px] text-muted">Requires admin role in the default workspace.</p>
                  ) : null}
                </form>
              </div>

              <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
                <section className="octo-card p-5 xl:col-span-6 space-y-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <h2 className="text-base font-bold text-ink">Arm brief &amp; default model</h2>
                    <select
                      aria-label="Select arm for brief"
                      className="octo-select !w-auto text-xs"
                      value={selectedArmId}
                      onChange={(e) => {
                        const next = e.target.value;
                        setSelectedArmId(next);
                        void loadArmBrief(next);
                      }}
                    >
                      {qualityArms.map((a) => (
                        <option key={a.id} value={a.id}>{a.name} ({a.id})</option>
                      ))}
                    </select>
                  </div>
                  {qualityErrors.arms ? (
                    <ErrorBanner title="Could not load arms" message={qualityErrors.arms} onRetry={() => void loadQuality()} />
                  ) : null}
                  {qualityErrors.providers ? (
                    <ErrorBanner title="Could not load providers" message={qualityErrors.providers} onRetry={() => void loadQuality()} />
                  ) : null}
                  {briefError ? (
                    <ErrorBanner title="Could not load this arm's brief" message={briefError} onRetry={() => void loadArmBrief(selectedArmId)} />
                  ) : !briefReady ? (
                    selectedArmId ? <p className="text-xs text-muted">Loading brief…</p> : null
                  ) : armBrief?.current ? (
                    <p className="text-xs text-muted">
                      Active brief v{armBrief.current.version} · {armBrief.history.length} saved revision{armBrief.history.length === 1 ? '' : 's'}
                    </p>
                  ) : (
                    <p className="text-xs text-muted">No brief saved for this arm yet.</p>
                  )}
                  <form onSubmit={handleSaveArmBrief} className="space-y-2.5">
                    <div>
                      <label htmlFor="brief-purpose" className="octo-label">Purpose</label>
                      <textarea id="brief-purpose" className="octo-textarea text-xs" rows={2} disabled={briefLocked} value={briefPurpose} onChange={(e) => setBriefPurpose(e.target.value)} placeholder="What this arm should focus on" />
                    </div>
                    <div>
                      <label htmlFor="brief-refuse" className="octo-label">Refuse when</label>
                      <input id="brief-refuse" className="octo-input text-xs" disabled={briefLocked} value={briefRefuse} onChange={(e) => setBriefRefuse(e.target.value)} placeholder="Conditions to decline or flag" />
                    </div>
                    <div>
                      <label htmlFor="brief-good" className="octo-label">Good result criteria</label>
                      <input id="brief-good" className="octo-input text-xs" disabled={briefLocked} value={briefGoodResult} onChange={(e) => setBriefGoodResult(e.target.value)} placeholder="What a strong answer looks like" />
                    </div>
                    <button type="submit" className="octo-btn octo-btn-teal" disabled={briefLocked || busy}>
                      Save Arm Brief
                    </button>
                  </form>

                  <form onSubmit={handleSaveArmModel} className="pt-3 border-t border-[var(--border)] space-y-2.5">
                    <h3 className="text-sm font-bold text-ink">Default provider &amp; model</h3>
                    <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                      <div>
                        <label htmlFor="arm-def-prov" className="octo-label">Provider</label>
                        <select id="arm-def-prov" className="octo-select text-xs" disabled={briefLocked} value={armDefProviderId} onChange={(e) => setArmDefProviderId(e.target.value)}>
                          <option value="">Built-in local kernel</option>
                          {providers
                            .filter((p) => p.kind === 'openai_compat' || p.kind === 'anthropic' || p.kind === 'gemini')
                            .map((p) => (
                              <option key={p.id} value={p.id}>{p.name} ({p.kind})</option>
                            ))}
                        </select>
                      </div>
                      <div>
                        <label htmlFor="arm-def-model" className="octo-label">Model override (optional)</label>
                        <input id="arm-def-model" className="octo-input font-mono text-xs" disabled={briefLocked} value={armDefModel} onChange={(e) => setArmDefModel(e.target.value)} placeholder="Use provider default" />
                      </div>
                    </div>
                    <button type="submit" className="octo-btn octo-btn-primary" disabled={briefLocked || busy}>
                      Save Default Model
                    </button>
                  </form>
                </section>

                <section className="octo-card p-5 xl:col-span-6 space-y-3">
                  <h2 className="text-base font-bold text-ink">Reviewer calibration</h2>
                  {qualityErrors.stats ? (
                    <ErrorBanner title="Could not load reviewer statistics" message={qualityErrors.stats} onRetry={() => void loadQuality()} />
                  ) : null}
                  {reviewStats.length === 0 ? qualityErrors.stats ? null : (
                    <EmptyState compact title="No reviews recorded yet" description="Enable answer review in Router Studio to track reviewer agreement and rejection rates." />
                  ) : (
                    <div className="octo-table-wrap">
                      <table className="octo-table">
                        <thead>
                          <tr>
                            <th>Reviewer</th>
                            <th>Reviews</th>
                            <th>Approve / Reject</th>
                            <th>Flags</th>
                          </tr>
                        </thead>
                        <tbody>
                          {reviewStats.map((rs) => (
                            <tr key={rs.reviewer_arm_id}>
                              <td className="font-semibold text-ink">{rs.reviewer_arm_name}</td>
                              <td className="font-mono text-xs tabular">{rs.reviews}</td>
                              <td className="font-mono text-xs tabular">{rs.approve} / {rs.reject}</td>
                              <td>
                                {rs.never_rejects ? (
                                  <StatusPill tone="warn">Never rejects</StatusPill>
                                ) : rs.always_rejects ? (
                                  <StatusPill tone="warn">Always rejects</StatusPill>
                                ) : (
                                  <StatusPill tone="good">Balanced</StatusPill>
                                )}
                              </td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}
                </section>
              </div>

              <section className="octo-card p-5 space-y-3">
                <h2 className="text-base font-bold text-ink">Recent external model calls</h2>
                {qualityErrors.calls ? (
                  <ErrorBanner title="Could not load model calls" message={qualityErrors.calls} onRetry={() => void loadQuality()} />
                ) : null}
                {modelCalls.length === 0 ? qualityErrors.calls ? null : (
                  <EmptyState compact title="No external model calls yet" description="Calls to configured OpenAI-compatible, Anthropic, or Gemini providers appear here with token counts and cost." />
                ) : (
                  <div className="octo-table-wrap">
                    <table className="octo-table">
                      <thead>
                        <tr>
                          <th>Task</th>
                          <th>Purpose</th>
                          <th>Provider / Model</th>
                          <th>Status</th>
                          <th>Tokens (in / out)</th>
                          <th>Cost (USD)</th>
                        </tr>
                      </thead>
                      <tbody>
                        {modelCalls.map((mc) => (
                          <tr key={mc.id}>
                            <td className="font-mono text-xs">{mc.task_id}</td>
                            <td className="text-xs">{mc.purpose}</td>
                            <td className="font-mono text-xs">{mc.provider_name} · {mc.model}</td>
                            <td><StatusPill tone={mc.status === 'completed' ? 'good' : mc.status === 'started' ? 'info' : 'bad'}>{mc.status}</StatusPill></td>
                            <td className="font-mono text-xs tabular">
                              {mc.input_tokens ?? '—'} / {mc.output_tokens ?? '—'}
                            </td>
                            <td className="font-mono text-xs tabular">
                              {mc.cost_usd_micros != null ? `$${(mc.cost_usd_micros / 1_000_000).toFixed(6)}` : '—'}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                )}
              </section>
            </>
          )}
        </div>
      ) : null}

      {/* Account & Custom Arm */}
      {tab === 'account' ? (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-12" {...tabPanelProps('settings', 'account')}>
          <div className="xl:col-span-6 space-y-4">
            <section className="octo-card p-5 space-y-2 text-xs">
              <h2 className="text-base font-bold text-ink">Profile & workspace</h2>
              <div className="grid grid-cols-2 gap-3 pt-1">
                <div className="octo-inset p-3">
                  <div className="text-muted">User</div>
                  <div className="font-bold text-ink mt-0.5">{user.display_name} (@{user.username})</div>
                </div>
                <div className="octo-inset p-3">
                  <div className="text-muted">Role</div>
                  <div className="mt-0.5"><StatusPill tone="info">{user.role}</StatusPill></div>
                </div>
                <div className="octo-inset p-3">
                  <div className="text-muted">Workspace</div>
                  <div className="font-mono text-ink mt-0.5 truncate">{user.workspace_id}</div>
                </div>
                <div className="octo-inset p-3">
                  <div className="text-muted">Wallet</div>
                  <div className="font-mono text-ink mt-0.5 truncate">{user.wallet_id}</div>
                </div>
              </div>
            </section>

            <form onSubmit={handleChangePassword} className="octo-card p-5 space-y-3">
              <h2 className="text-base font-bold text-ink">Change password</h2>
              <div>
                <label htmlFor="pw-curr" className="octo-label">Current password</label>
                <input id="pw-curr" type="password" autoComplete="current-password" maxLength={256} className="octo-input" value={currPw} onChange={(e) => setCurrPw(e.target.value)} />
              </div>
              <div>
                <label htmlFor="pw-new" className="octo-label">New password</label>
                <input id="pw-new" type="password" autoComplete="new-password" maxLength={256} className="octo-input" value={newPw} onChange={(e) => setNewPw(e.target.value)} />
                <PasswordMeter password={newPw} />
              </div>
              <p className="text-xs text-muted">
                Changing your password signs out your other sessions and revokes all of your API keys.
              </p>
              <button type="submit" className="octo-btn octo-btn-primary" disabled={busy}>Update Password</button>
            </form>
          </div>

          {isAdmin ? (
            <form onSubmit={handleCreateArm} className="octo-card p-5 xl:col-span-6 space-y-3 h-fit">
              <h2 className="text-base font-bold text-ink">Register custom arm</h2>
              <div className="grid grid-cols-3 gap-3">
                <div className="col-span-2">
                  <label htmlFor="arm-name" className="octo-label">Name</label>
                  <input id="arm-name" className="octo-input" value={armName} onChange={(e) => setArmName(e.target.value)} placeholder="e.g. Kelp" />
                </div>
                <div>
                  <label htmlFor="arm-emoji" className="octo-label">Emoji</label>
                  <input id="arm-emoji" className="octo-input" value={armEmoji} onChange={(e) => setArmEmoji(e.target.value)} />
                </div>
              </div>
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <label htmlFor="arm-role" className="octo-label">Role</label>
                  <input id="arm-role" className="octo-input" value={armRole} onChange={(e) => setArmRole(e.target.value)} />
                </div>
                <div>
                  <label htmlFor="arm-tier" className="octo-label">Tier</label>
                  <select id="arm-tier" className="octo-select" value={armTier} onChange={(e) => setArmTier(e.target.value)}>
                    <option value="core">core</option>
                    <option value="edge">edge</option>
                    <option value="enclave">enclave</option>
                    <option value="cloud">cloud</option>
                  </select>
                </div>
              </div>
              <div>
                <label htmlFor="arm-spec" className="octo-label">Specialty</label>
                <input id="arm-spec" className="octo-input" value={armSpecialty} onChange={(e) => setArmSpecialty(e.target.value)} placeholder="e.g. Data Normalization" />
              </div>
              <div>
                <label htmlFor="arm-caps" className="octo-label">Capabilities (comma-separated)</label>
                <input id="arm-caps" className="octo-input" value={armCaps} onChange={(e) => setArmCaps(e.target.value)} />
              </div>
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <label htmlFor="arm-cost" className="octo-label">Base cost (KEX)</label>
                  <input id="arm-cost" className="octo-input font-mono" value={armCostKex} onChange={(e) => setArmCostKex(e.target.value)} />
                </div>
                <div>
                  <label htmlFor="arm-accent" className="octo-label">Accent color</label>
                  <input id="arm-accent" type="color" className="octo-input h-10 !p-1" value={armAccent} onChange={(e) => setArmAccent(e.target.value)} />
                </div>
              </div>
              <button type="submit" className="octo-btn octo-btn-teal w-full" disabled={busy}>
                <Plus className="h-4 w-4" />
                Register Arm
              </button>
            </form>
          ) : null}
        </div>
      ) : null}

      {/* Admin: Users & Audit */}
      {tab === 'admin' && isAdmin ? (
        <div className="space-y-5" {...tabPanelProps('settings', 'admin')}>
          <div className="grid grid-cols-1 gap-5 xl:grid-cols-12">
            <form onSubmit={handleCreateUser} className="octo-card p-5 xl:col-span-4 space-y-3 h-fit">
              <h2 className="text-base font-bold text-ink">Create user</h2>
              <input className="octo-input" placeholder="Username" aria-label="New username" value={uName} onChange={(e) => setUName(e.target.value)} />
              <input className="octo-input" placeholder="Display name" aria-label="New display name" value={uDisplay} onChange={(e) => setUDisplay(e.target.value)} />
              <input type="password" autoComplete="new-password" maxLength={256} className="octo-input" placeholder="Password (12+ chars)" aria-label="New user password" value={uPw} onChange={(e) => setUPw(e.target.value)} />
              <select className="octo-select" aria-label="New user role" value={uRole} onChange={(e) => setURole(e.target.value as UserRole)}>
                <option value="viewer">viewer</option>
                <option value="agent">agent</option>
                <option value="operator">operator</option>
                <option value="admin">admin</option>
              </select>
              <button type="submit" className="octo-btn octo-btn-primary w-full" disabled={busy}>Create User</button>
            </form>

            <section className="octo-card p-5 xl:col-span-8 space-y-3">
              <h2 className="text-base font-bold text-ink">Users on this node</h2>
              {loadingAdmin && users.length === 0 && !usersError ? (
                <LoadingBlock label="Loading users…" />
              ) : usersError ? (
                <ErrorBanner title="Could not load users" message={usersError} onRetry={() => void loadAdmin()} />
              ) : (
                <div className="octo-table-wrap">
                  <table className="octo-table">
                    <thead>
                      <tr>
                        <th>User</th>
                        <th>Role</th>
                        <th>Workspace</th>
                        <th>Status</th>
                        <th scope="col"><span className="sr-only">Actions</span></th>
                      </tr>
                    </thead>
                    <tbody>
                      {users.map((u) => {
                        const inactive = u.active === false || u.is_active === false || Boolean(u.deactivated_at);
                        return (
                          <tr key={u.id}>
                            <td>
                              <div className="font-semibold text-ink">{u.display_name}</div>
                              <div className="text-xs text-muted">@{u.username}</div>
                            </td>
                            <td><StatusPill tone="info">{u.role}</StatusPill></td>
                            <td className="font-mono text-xs text-muted">{u.workspace_id}</td>
                            <td><StatusPill tone={inactive ? 'bad' : 'good'}>{inactive ? 'Deactivated' : 'Active'}</StatusPill></td>
                            <td className="text-right">
                              {!inactive && u.id !== user.id ? (
                                <button type="button" className="octo-btn octo-btn-danger octo-btn-sm" onClick={() => setDeactivateUser(u)}>
                                  <UserX className="h-3.5 w-3.5" />
                                  Deactivate
                                </button>
                              ) : null}
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              )}
            </section>
          </div>

          <section className="octo-card p-5 space-y-3">
            <div className="flex items-center gap-2">
              <Shield className="h-4 w-4 text-teal" />
              <h2 className="text-base font-bold text-ink">Audit log</h2>
            </div>
            {loadingAdmin && audit.length === 0 && !auditError ? (
              <LoadingBlock label="Loading audit log…" />
            ) : auditError ? (
              <ErrorBanner title="Could not load audit log" message={auditError} onRetry={() => void loadAdmin()} />
            ) : audit.length === 0 ? (
              <p className="text-xs text-muted">No audit events recorded yet.</p>
            ) : (
              <div className="octo-table-wrap">
                <table className="octo-table">
                  <thead>
                    <tr>
                      <th>Action</th>
                      <th>Actor</th>
                      <th>Target</th>
                      <th>Outcome</th>
                      <th>Detail</th>
                      <th>Time</th>
                    </tr>
                  </thead>
                  <tbody>
                    {audit.map((a) => (
                      <tr key={a.id}>
                        <td className="font-mono text-xs font-semibold text-ink">{a.action}</td>
                        <td className="text-xs">{a.actor_username ?? a.actor ?? a.actor_id ?? 'system'}</td>
                        <td className="font-mono text-xs text-muted">{a.target ?? a.resource ?? '—'}</td>
                        <td>
                          <StatusPill
                            tone={
                              a.outcome === 'denied' ||
                              a.outcome === 'error' ||
                              a.outcome === 'quorum_failed'
                                ? 'bad'
                                : 'neutral'
                            }
                          >
                            {a.outcome ?? 'ok'}
                          </StatusPill>
                        </td>
                        <td className="text-xs text-muted max-w-xs truncate">
                          {a.detail || '—'}
                        </td>
                        <td className="text-xs text-muted whitespace-nowrap">{formatDateTime(a.created_at)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        </div>
      ) : null}

      {/* About */}
      {tab === 'about' ? (
        <section className="octo-card p-6 max-w-2xl space-y-4" {...tabPanelProps('settings', 'about')}>
          <div className="flex items-center gap-4">
            <img src="/brand/svg/logo-mark.svg" alt="OctopAI" className="h-16 w-16" />
            <div>
              <h2 className="font-display text-2xl font-bold text-ink">
                {status ? `OctopAI v${status.version}` : 'OctopAI'}
              </h2>
              <p className="text-xs text-muted">
                Distributed Cognitive Fabric · Authors:{' '}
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
              </p>
              <p className="text-xs text-muted">License: Apache-2.0 · KeyExchange.org</p>
            </div>
          </div>
          {status ? (
            <div className="octo-inset p-4 space-y-2 text-xs font-mono">
              <div><span className="text-muted">Node ID:</span> {status.node_id}</div>
              <div className="break-all"><span className="text-muted">Node DID:</span> {status.node_did}</div>
              <div><span className="text-muted">Signatures:</span> {status.pq_algorithm}</div>
              <div className="break-all"><span className="text-muted">PQ fingerprint:</span> {status.pq_public_key_fingerprint}</div>
            </div>
          ) : null}
          <a href="/docs/" className="octo-btn octo-btn-teal">
            <BookOpen className="h-4 w-4" />
            Open Interactive Documentation
          </a>
        </section>
      ) : null}

      <ConfirmModal
        open={Boolean(deleteProv)}
        title="Remove provider?"
        description={deleteProv ? `Delete "${deleteProv.name}" and its encrypted API key?` : ''}
        confirmLabel="Remove"
        danger
        busy={busy}
        onConfirm={async () => {
          if (!deleteProv || !beginBusy()) return;
          try {
            await api.deleteProvider(deleteProv.id);
            notify({ title: 'Provider removed', tone: 'neutral' });
            setDeleteProv(null);
            await loadProviders();
          } catch (err) {
            notify({ title: 'Remove failed', message: errorMessage(err), tone: 'bad' });
          } finally {
            endBusy();
          }
        }}
        onCancel={() => setDeleteProv(null)}
      />

      <ConfirmModal
        open={Boolean(revokeKey)}
        title="Revoke API key?"
        description={revokeKey ? `Immediately revoke "${revokeKey.label}" (${revokeKey.prefix}…)?` : ''}
        confirmLabel="Revoke key"
        danger
        busy={busy}
        onConfirm={async () => {
          if (!revokeKey || !beginBusy()) return;
          try {
            await api.revokeApiKey(revokeKey.id);
            notify({ title: 'API key revoked', tone: 'warn' });
            setRevokeKey(null);
            await loadKeys();
          } catch (err) {
            notify({ title: 'Revoke failed', message: errorMessage(err), tone: 'bad' });
          } finally {
            endBusy();
          }
        }}
        onCancel={() => setRevokeKey(null)}
      />

      <ConfirmModal
        open={Boolean(deactivateUser)}
        title="Deactivate user?"
        description={
          deactivateUser
            ? `Deactivate @${deactivateUser.username} and immediately invalidate all active sessions and API keys?`
            : ''
        }
        confirmLabel="Deactivate"
        danger
        busy={busy}
        onConfirm={async () => {
          if (!deactivateUser || !beginBusy()) return;
          try {
            await api.deactivateUser(deactivateUser.id);
            notify({ title: 'User deactivated', tone: 'warn' });
            setDeactivateUser(null);
            await loadAdmin();
          } catch (err) {
            notify({ title: 'Deactivate failed', message: errorMessage(err), tone: 'bad' });
          } finally {
            endBusy();
          }
        }}
        onCancel={() => setDeactivateUser(null)}
      />
    </div>
  );
}
