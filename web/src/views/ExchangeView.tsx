// OctopAI v2.0.0 — KeyExchange Ledger, AP2 Mandates, x402 & Marketplace View
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { useCallback, useEffect, useMemo, useState, type FormEvent } from 'react';
import {
  ArrowRightLeft,
  Download,
  Lock,
  Plus,
  ShieldCheck,
  ShoppingBag,
} from 'lucide-react';
import { ConfirmModal, Modal } from '../components/Modal';
import {
  CopyButton,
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
import { ApiError, api, errorMessage } from '../lib/api';
import {
  clampPct,
  decodeBase64Json,
  downloadJsonFile,
  formatDateTime,
  formatKex,
  formatKexCompact,
  hasRole,
  parseKexToUkex,
  pluralize,
  productPriceUkex,
  shortHash,
} from '../lib/format';
import type {
  ArmSummary,
  LedgerOverviewResponse,
  LedgerVerifyResponse,
  Mandate,
  Product,
  UserProfile,
  X402Challenge,
} from '../lib/types';

interface ExchangeViewProps {
  user: UserProfile;
  arms: ArmSummary[];
  onRefreshStatus: () => Promise<void> | void;
  notify: NotifyFn;
}

type SubTab = 'market' | 'wallets' | 'mandates' | 'journal';

const EXCHANGE_TABS: ReadonlyArray<TabDef<SubTab>> = [
  { id: 'market', label: 'Marketplace' },
  { id: 'wallets', label: 'Wallets & Transfers' },
  { id: 'mandates', label: 'AP2 Mandates' },
  { id: 'journal', label: 'Journal & Proof' },
];

function isMandateExpired(m: Mandate): boolean {
  if (m.status === 'expired') return true;
  if (m.expires_at) {
    const exp = Date.parse(m.expires_at);
    if (!Number.isNaN(exp) && exp <= Date.now()) return true;
  }
  return false;
}

export function ExchangeView({ user, arms, onRefreshStatus, notify }: ExchangeViewProps) {
  const [tab, setTab] = useState<SubTab>('market');
  const [ledger, setLedger] = useState<LedgerOverviewResponse | null>(null);
  const [products, setProducts] = useState<Product[]>([]);
  const [loading, setLoading] = useState(true);
  const [errMsg, setErrMsg] = useState<string | null>(null);

  // Publish product form
  const [pubOpen, setPubOpen] = useState(false);
  const [pubErr, setPubErr] = useState<string | null>(null);
  const [pubBusy, setPubBusy] = useState(false);
  const [pTitle, setPTitle] = useState('');
  const [pSummary, setPSummary] = useState('');
  const [pCategory, setPCategory] = useState('research');
  const [pArm, setPArm] = useState('arm-coral');
  const [pContent, setPContent] = useState('');
  const [pPriceKex, setPPriceKex] = useState('1.50');
  const [pTokens, setPTokens] = useState('800');
  const [pParents, setPParents] = useState<string[]>([]);

  // x402 & purchase state
  const [challengeModal, setChallengeModal] = useState<{
    product: Product;
    challenge: X402Challenge;
    headerRaw: string | null;
  } | null>(null);
  const [openedModal, setOpenedModal] = useState<{
    title: string;
    content: string;
    receipt: unknown;
    paymentToken?: string;
  } | null>(null);
  const [buyerAccount, setBuyerAccount] = useState(user.wallet_id || 'acct:operator');
  const [buyerMandate, setBuyerMandate] = useState('');
  const [busyId, setBusyId] = useState<string | null>(null);

  // Transfer form
  const [txFrom, setTxFrom] = useState(user.wallet_id || 'acct:operator');
  const [txTo, setTxTo] = useState('acct:arm-coral');
  const [txAmount, setTxAmount] = useState('1.00');
  const [txMemo, setTxMemo] = useState('');
  const [txMandate, setTxMandate] = useState('');
  const [transferBusy, setTransferBusy] = useState(false);

  // Mandate form
  const [mLabel, setMLabel] = useState('');
  const [mAccount, setMAccount] = useState(user.wallet_id || 'acct:operator');
  const [mMaxTotal, setMMaxTotal] = useState('10.00');
  const [mMaxTx, setMMaxTx] = useState('2.00');
  const [mCats, setMCats] = useState('reason, research, transfer, compute');
  const [mTtl, setMTtl] = useState('3600');
  const [mandateBusy, setMandateBusy] = useState(false);
  const [revokeTarget, setRevokeTarget] = useState<Mandate | null>(null);
  const [revokeBusy, setRevokeBusy] = useState(false);

  // Verify & anchor
  const [verifyRes, setVerifyRes] = useState<LedgerVerifyResponse | null>(null);
  const [anchor, setAnchor] = useState<Record<string, unknown> | null>(null);

  const canAgent = hasRole(user.role, 'agent');
  const canOperator = hasRole(user.role, 'operator');

  useEffect(() => {
    const wallet = user.wallet_id || 'acct:operator';
    setBuyerAccount(wallet);
    setTxFrom(wallet);
    setMAccount(wallet);
  }, [user.wallet_id]);

  const load = useCallback(async () => {
    try {
      const [ov, mk] = await Promise.all([api.getLedgerOverview(), api.listProducts()]);
      setLedger(ov);
      setProducts(mk.products ?? []);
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

  // Keep every account picker on an account that is really in the list. A select whose value
  // is not among its options shows the first option while the form would submit the hidden
  // value, so a transfer could go to an account the user never saw selected.
  const accountIds = useMemo(() => (ledger?.accounts ?? []).map((a) => a.id), [ledger]);
  useEffect(() => {
    if (accountIds.length === 0) return;
    const keepOrFirst = (current: string) =>
      accountIds.includes(current) ? current : accountIds[0];
    setBuyerAccount(keepOrFirst);
    setTxFrom(keepOrFirst);
    setTxTo(keepOrFirst);
    setMAccount(keepOrFirst);
  }, [accountIds]);
  const transferReady =
    accountIds.includes(txFrom) && accountIds.includes(txTo) && txFrom !== txTo;

  const activeMandates = (ledger?.mandates ?? []).filter(
    (m) => !m.revoked && (!m.status || m.status === 'active') && !isMandateExpired(m),
  );

  const handlePublish = async (e: FormEvent) => {
    e.preventDefault();
    const priceUkex = parseKexToUkex(pPriceKex);
    const tokens = Number(pTokens);
    if (!pTitle.trim() || !pContent.trim() || priceUkex === null || priceUkex <= 0 || !Number.isFinite(tokens)) {
      setPubErr('Provide a title, content, and valid positive KEX price.');
      return;
    }
    if (priceUkex < 100) {
      setPubErr('Base price must be at least 0.0001 KEX (100 ukex).');
      return;
    }
    setPubErr(null);
    setPubBusy(true);
    try {
      const res = await api.publishProduct({
        title: pTitle.trim(),
        summary: pSummary.trim() || pTitle.trim(),
        category: pCategory.trim() || 'research',
        producer_arm_id: pArm,
        content: pContent,
        base_price_ukex: priceUkex,
        compute_tokens: Math.max(1, Math.round(tokens)),
        ...(pParents.length ? { parent_product_ids: pParents } : {}),
      });
      setPubOpen(false);
      setPTitle('');
      setPSummary('');
      setPContent('');
      setPParents([]);
      notify({
        title: 'Product published',
        message: `${res.product.title} signed and listed.`,
        tone: 'good',
        sticker: 'settled',
      });
      await Promise.all([load(), Promise.resolve(onRefreshStatus())]);
    } catch (err) {
      setPubErr(errorMessage(err));
    } finally {
      setPubBusy(false);
    }
  };

  const handleTryAccess = async (product: Product) => {
    setBusyId(product.id);
    try {
      const res = await api.accessProduct(product.id);
      if (res.kind === 'payment_required') {
        setChallengeModal({ product, challenge: res.challenge, headerRaw: res.headerRaw });
      } else {
        setChallengeModal(null);
        setOpenedModal({
          title: product.title,
          content: res.data.content,
          receipt: res.data.receipt,
        });
        void load();
      }
    } catch (err) {
      notify({ title: 'Access check failed', message: errorMessage(err), tone: 'bad' });
    } finally {
      setBusyId(null);
    }
  };

  const handlePurchase = async (product: Product, nonce?: string) => {
    setBusyId(product.id);
    try {
      let challengeNonce = nonce;
      if (!challengeNonce) {
        const access = await api.accessProduct(product.id);
        if (access.kind === 'granted') {
          setOpenedModal({
            title: product.title,
            content: access.data.content,
            receipt: access.data.receipt,
          });
          void load();
          return;
        }
        const quoted = access.challenge.accepts?.[0]?.max_amount_required_ukex;
        const displayed = productPriceUkex(product);
        if (typeof quoted === 'number' && quoted > displayed) {
          setChallengeModal({ product, challenge: access.challenge, headerRaw: access.headerRaw });
          notify({
            title: 'Price updated',
            message: `Price increased to ${formatKexCompact(quoted)}. Confirm the new quote before paying.`,
            tone: 'warn',
          });
          void load();
          return;
        }
        challengeNonce = access.challenge.accepts?.[0]?.nonce;
        if (!challengeNonce) {
          throw new Error('Server did not return an x402 challenge nonce.');
        }
      }
      const res = await api.purchaseProduct(product.id, {
        buyer_account_id: buyerAccount,
        ...(buyerMandate ? { mandate_id: buyerMandate } : {}),
        x402_nonce: challengeNonce,
      });
      setChallengeModal(null);
      setOpenedModal({
        title: product.title,
        content: res.content,
        receipt: res.receipt,
        paymentToken: res.payment_token,
      });
      notify({
        title: `Purchased ${product.title}`,
        message: `Settled via double-entry ledger (${formatKexCompact(res.receipt?.amount_ukex ?? res.entry.amount_ukex)}).`,
        tone: 'good',
        sticker: 'settled',
      });
      await Promise.all([load(), Promise.resolve(onRefreshStatus())]);
    } catch (err) {
      notify({ title: 'Purchase failed', message: errorMessage(err), tone: 'bad' });
      if (nonce && err instanceof ApiError && (err.status === 409 || err.status === 400)) {
        void load();
        try {
          const fresh = await api.accessProduct(product.id);
          if (fresh.kind === 'payment_required') {
            setChallengeModal({ product, challenge: fresh.challenge, headerRaw: fresh.headerRaw });
          } else {
            setChallengeModal(null);
            setOpenedModal({
              title: product.title,
              content: fresh.data.content,
              receipt: fresh.data.receipt,
            });
          }
        } catch {
          // Leave existing dialog open if refresh fails
        }
      }
    } finally {
      setBusyId(null);
    }
  };

  const handleTransfer = async (e: FormEvent) => {
    e.preventDefault();
    const amt = parseKexToUkex(txAmount);
    if (amt === null || amt <= 0) {
      setErrMsg('Enter a valid positive KEX transfer amount.');
      return;
    }
    if (!transferReady) {
      setErrMsg('Choose two different accounts from the list before posting a transfer.');
      return;
    }
    setErrMsg(null);
    setTransferBusy(true);
    try {
      const res = await api.transfer({
        from_account: txFrom,
        to_account: txTo,
        amount_ukex: amt,
        memo: txMemo.trim() || 'Manual transfer',
        ...(txMandate ? { mandate_id: txMandate } : {}),
      });
      setTxMemo('');
      notify({
        title: 'Transfer settled',
        message: `${formatKexCompact(res.entry.amount_ukex)} from ${txFrom} to ${txTo}`,
        tone: 'good',
        sticker: 'settled',
      });
      await Promise.all([load(), Promise.resolve(onRefreshStatus())]);
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setTransferBusy(false);
    }
  };

  const handleCreateMandate = async (e: FormEvent) => {
    e.preventDefault();
    const total = parseKexToUkex(mMaxTotal);
    const perTx = parseKexToUkex(mMaxTx);
    const ttl = Number(mTtl);
    const categories = mCats
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    if (!mLabel.trim() || !total || !perTx || !Number.isFinite(ttl) || ttl <= 0) {
      setErrMsg('Provide a label, positive KEX ceilings, and TTL in seconds.');
      return;
    }
    if (categories.length === 0) {
      setErrMsg('Enter at least one allowed category (or * for all).');
      return;
    }
    setErrMsg(null);
    setMandateBusy(true);
    try {
      const res = await api.createMandate({
        label: mLabel.trim(),
        account_id: mAccount,
        max_total_ukex: total,
        max_per_tx_ukex: perTx,
        allowed_categories: categories,
        ttl_seconds: Math.round(ttl),
      });
      setMLabel('');
      notify({
        title: 'AP2 mandate signed',
        message: `${res.mandate.label} (${formatKex(res.mandate.max_total_ukex)} ceiling)`,
        tone: 'good',
        sticker: 'settled',
      });
      await load();
    } catch (err) {
      setErrMsg(errorMessage(err));
    } finally {
      setMandateBusy(false);
    }
  };

  const handleRevoke = async () => {
    if (!revokeTarget) return;
    setRevokeBusy(true);
    try {
      await api.revokeMandate(revokeTarget.id);
      notify({ title: 'Mandate revoked', message: revokeTarget.label, tone: 'warn' });
      setRevokeTarget(null);
      await load();
    } catch (err) {
      notify({ title: 'Revoke failed', message: errorMessage(err), tone: 'bad' });
    } finally {
      setRevokeBusy(false);
    }
  };

  const handleVerify = async () => {
    try {
      const res = await api.verifyLedger();
      setVerifyRes(res);
      const ok = Boolean(res.valid ?? (res.balanced && res.chain_valid));
      notify({
        title: ok ? 'Ledger verified' : 'Ledger check failed',
        message: `Head ${shortHash(res.head_hash, 10, 6)}`,
        tone: ok ? 'good' : 'bad',
        sticker: ok ? 'settled' : 'slashed',
      });
    } catch (err) {
      notify({ title: 'Verify failed', message: errorMessage(err), tone: 'bad' });
    }
  };

  const handleExportAnchor = async () => {
    try {
      const res = await api.getLedgerAnchor();
      setAnchor(res);
      notify({
        title: 'Merkle anchor exported',
        message: 'Signed with Ed25519 and ML-DSA-65.',
        tone: 'info',
        sticker: 'consensus',
      });
    } catch (err) {
      notify({ title: 'Anchor export failed', message: errorMessage(err), tone: 'bad' });
    }
  };

  if (loading && !ledger) {
    return <LoadingBlock label="Loading KeyExchange ledger and marketplace…" />;
  }

  const inv = ledger?.invariant;

  return (
    <div className="space-y-5 octo-view-enter">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <TabList
          idBase="exchange"
          label="Exchange sections"
          tabs={EXCHANGE_TABS}
          active={tab}
          onChange={setTab}
        />
        {inv ? (
          <StatusPill tone={inv.balanced && inv.chain_valid ? 'good' : 'bad'}>
            {inv.balanced && inv.chain_valid ? 'Balanced & chain valid' : 'Invariant alert'} ·{' '}
            {pluralize(inv.entries_count, 'entry', 'entries')}
          </StatusPill>
        ) : null}
      </div>

      {errMsg ? <ErrorBanner message={errMsg} onRetry={() => void load()} /> : null}

      {/* Marketplace */}
      {tab === 'market' ? (
        <div className="space-y-4" {...tabPanelProps('exchange', 'market')}>
          <h2 className="sr-only">Marketplace products</h2>
          <div className="octo-card p-4 flex flex-wrap items-center justify-between gap-3">
            <div className="flex flex-wrap items-center gap-3 text-xs">
              <label className="flex items-center gap-1.5">
                <span className="text-muted font-semibold">Buyer wallet</span>
                <select
                  className="octo-select !w-auto !py-1.5 text-xs font-mono"
                  value={buyerAccount}
                  onChange={(e) => setBuyerAccount(e.target.value)}
                >
                  {(ledger?.accounts ?? []).map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.id} ({formatKex(a.balance_ukex)})
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex items-center gap-1.5">
                <span className="text-muted font-semibold">Mandate</span>
                <select
                  className="octo-select !w-auto !py-1.5 text-xs"
                  value={buyerMandate}
                  onChange={(e) => setBuyerMandate(e.target.value)}
                >
                  <option value="">None</option>
                  {activeMandates.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.label}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <button
              type="button"
              className="octo-btn octo-btn-primary"
              disabled={!canAgent}
              onClick={() => {
                setPubErr(null);
                setPubOpen(true);
              }}
            >
              <Plus className="h-4 w-4" />
              Publish Product
            </button>
            {!canAgent ? (
              <p className="w-full text-[11px] text-muted">
                Publishing or purchasing products requires agent, operator, or admin role.
              </p>
            ) : null}
          </div>

          {products.length === 0 ? (
            <EmptyState
              sticker="settled"
              title="No products listed yet"
              description="Publish a signed value-add product to test live HTTP 402 (x402) challenges, dynamic KEX pricing, and 5% parent provenance royalties."
              action={
                canAgent ? (
                  <button
                    type="button"
                    className="octo-btn octo-btn-primary octo-btn-sm"
                    onClick={() => {
                      setPubErr(null);
                      setPubOpen(true);
                    }}
                  >
                    Publish first product
                  </button>
                ) : undefined
              }
            />
          ) : (
            <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
              {products.map((prod) => {
                const price = productPriceUkex(prod);
                const parents = prod.parent_product_ids ?? [];
                const isOwned = Boolean(prod.purchased || prod.owned);
                return (
                  <article key={prod.id} className="octo-card octo-card-interactive p-5 flex flex-col justify-between gap-4">
                    <div className="space-y-2">
                      <div className="flex items-start justify-between gap-2">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <StatusPill tone="info">{prod.category}</StatusPill>
                          {isOwned ? <StatusPill tone="good">Owned</StatusPill> : null}
                        </div>
                        <span className="font-mono text-sm font-bold text-coral tabular">
                          {formatKexCompact(price)}
                        </span>
                      </div>
                      <h3 className="text-base font-bold text-ink">{prod.title}</h3>
                      <p className="text-xs text-muted leading-relaxed">{prod.summary}</p>
                      <div className="flex flex-wrap gap-1.5 text-[11px] font-mono text-muted pt-1">
                        <span className="octo-pill">{prod.producer_arm_id}</span>
                        <span className="octo-pill">{prod.compute_tokens} tok</span>
                        {parents.length > 0 ? (
                          <StatusPill tone="indigo">
                            {pluralize(parents.length, 'parent')} · 5% royalty
                          </StatusPill>
                        ) : null}
                      </div>
                      {prod.content_hash || prod.blake3 ? (
                        <p className="text-[11px] font-mono text-muted">
                          BLAKE3 {shortHash(prod.content_hash ?? prod.blake3, 10, 6)}
                        </p>
                      ) : null}
                    </div>
                    <div className="flex flex-wrap gap-2 pt-2 border-t border-[var(--border)]">
                      {isOwned ? (
                        <button
                          type="button"
                          className="octo-btn octo-btn-teal octo-btn-sm flex-1"
                          disabled={busyId === prod.id}
                          onClick={() => void handleTryAccess(prod)}
                        >
                          Open
                        </button>
                      ) : (
                        <>
                          <button
                            type="button"
                            className="octo-btn octo-btn-sm flex-1"
                            disabled={busyId === prod.id}
                            onClick={() => void handleTryAccess(prod)}
                          >
                            <Lock className="h-3.5 w-3.5" />
                            Try x402 Access
                          </button>
                          <button
                            type="button"
                            className="octo-btn octo-btn-primary octo-btn-sm flex-1"
                            disabled={!canAgent || busyId === prod.id}
                            onClick={() => void handlePurchase(prod)}
                          >
                            <ShoppingBag className="h-3.5 w-3.5" />
                            Purchase & Open
                          </button>
                        </>
                      )}
                    </div>
                  </article>
                );
              })}
            </div>
          )}
        </div>
      ) : null}

      {/* Wallets & Transfers */}
      {tab === 'wallets' ? (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-12" {...tabPanelProps('exchange', 'wallets')}>
          <section className="octo-card p-5 xl:col-span-7 space-y-4">
            <h2 className="text-base font-bold text-ink">Accounts</h2>
            <div className="octo-table-wrap">
              <table className="octo-table">
                <thead>
                  <tr>
                    <th>Account</th>
                    <th>Kind</th>
                    <th className="text-right">Balance</th>
                  </tr>
                </thead>
                <tbody>
                  {(ledger?.accounts ?? []).map((acc) => (
                    <tr key={acc.id}>
                      <td className="font-mono text-xs font-semibold text-ink">{acc.id}</td>
                      <td className="text-xs text-muted">{acc.kind ?? acc.account_type ?? 'wallet'}</td>
                      <td className="text-right font-mono text-xs font-bold tabular">
                        {formatKex(acc.balance_ukex)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>

            <div className="pt-2 space-y-2">
              <h3 className="text-sm font-bold text-ink">Two-phase escrows</h3>
              {(ledger?.escrows ?? []).length === 0 ? (
                <p className="text-xs text-muted">No pending or recorded escrows yet.</p>
              ) : (
                <div className="octo-table-wrap">
                  <table className="octo-table">
                    <thead>
                      <tr>
                        <th>ID</th>
                        <th>From → To</th>
                        <th>Amount</th>
                        <th>Status</th>
                      </tr>
                    </thead>
                    <tbody>
                      {ledger?.escrows.map((es) => (
                        <tr key={es.id}>
                          <td className="font-mono text-xs">{shortHash(es.id, 8, 4)}</td>
                          <td className="font-mono text-xs">
                            {es.from_account ?? es.payer_account ?? '—'} →{' '}
                            {es.to_account ?? es.payee_account ?? '—'}
                          </td>
                          <td className="font-mono text-xs tabular">
                            {formatKexCompact(es.amount_ukex)}
                          </td>
                          <td>
                            <StatusPill
                              tone={
                                es.status === 'committed'
                                  ? 'good'
                                  : es.status === 'voided'
                                    ? 'warn'
                                    : 'info'
                              }
                            >
                              {es.status}
                            </StatusPill>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          </section>

          <form onSubmit={handleTransfer} className="octo-card p-5 xl:col-span-5 space-y-3.5 h-fit">
            <h2 className="text-base font-bold text-ink">Double-entry transfer</h2>
            <div>
              <label htmlFor="tx-from" className="octo-label">From account</label>
              <select id="tx-from" className="octo-select font-mono text-xs" value={txFrom} onChange={(e) => setTxFrom(e.target.value)}>
                {(ledger?.accounts ?? []).map((a) => (
                  <option key={a.id} value={a.id}>{a.id}</option>
                ))}
              </select>
            </div>
            <div>
              <label htmlFor="tx-to" className="octo-label">To account</label>
              <select id="tx-to" className="octo-select font-mono text-xs" value={txTo} onChange={(e) => setTxTo(e.target.value)}>
                {(ledger?.accounts ?? []).map((a) => (
                  <option key={a.id} value={a.id}>{a.id}</option>
                ))}
              </select>
            </div>
            <div>
              <label htmlFor="tx-amt" className="octo-label">Amount (KEX)</label>
              <input id="tx-amt" className="octo-input font-mono" value={txAmount} onChange={(e) => setTxAmount(e.target.value)} />
            </div>
            <div>
              <label htmlFor="tx-memo" className="octo-label">Memo</label>
              <input id="tx-memo" className="octo-input" value={txMemo} onChange={(e) => setTxMemo(e.target.value)} placeholder="e.g. Research grant" />
            </div>
            <div>
              <label htmlFor="tx-mandate" className="octo-label">AP2 mandate (optional)</label>
              <select id="tx-mandate" className="octo-select" value={txMandate} onChange={(e) => setTxMandate(e.target.value)}>
                <option value="">None</option>
                {activeMandates.map((m) => (
                  <option key={m.id} value={m.id}>{m.label}</option>
                ))}
              </select>
            </div>
            <button type="submit" className="octo-btn octo-btn-primary w-full" disabled={!canOperator || transferBusy}>
              <ArrowRightLeft className="h-4 w-4" />
              {transferBusy ? 'Posting…' : 'Post Transfer'}
            </button>
            {!canOperator ? (
              <p className="text-[11px] text-muted">Posting transfers requires operator or admin role.</p>
            ) : null}
          </form>
        </div>
      ) : null}

      {/* AP2 Mandates */}
      {tab === 'mandates' ? (
        <div className="grid grid-cols-1 gap-5 xl:grid-cols-12" {...tabPanelProps('exchange', 'mandates')}>
          <form onSubmit={handleCreateMandate} className="octo-card p-5 xl:col-span-5 space-y-3 h-fit">
            <h2 className="text-base font-bold text-ink">Create AP2 intent mandate</h2>
            <div>
              <label htmlFor="m-label" className="octo-label">Label</label>
              <input id="m-label" className="octo-input" value={mLabel} onChange={(e) => setMLabel(e.target.value)} placeholder="e.g. Nightly research budget" />
            </div>
            <div>
              <label htmlFor="m-acct" className="octo-label">Account</label>
              <select id="m-acct" className="octo-select font-mono text-xs" value={mAccount} onChange={(e) => setMAccount(e.target.value)}>
                {(ledger?.accounts ?? []).map((a) => (
                  <option key={a.id} value={a.id}>{a.id}</option>
                ))}
              </select>
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label htmlFor="m-total" className="octo-label">Max total (KEX)</label>
                <input id="m-total" className="octo-input font-mono" value={mMaxTotal} onChange={(e) => setMMaxTotal(e.target.value)} />
              </div>
              <div>
                <label htmlFor="m-tx" className="octo-label">Max per tx (KEX)</label>
                <input id="m-tx" className="octo-input font-mono" value={mMaxTx} onChange={(e) => setMMaxTx(e.target.value)} />
              </div>
            </div>
            <div>
              <label htmlFor="m-cats" className="octo-label">Allowed categories (use * for all)</label>
              <input id="m-cats" className="octo-input" value={mCats} onChange={(e) => setMCats(e.target.value)} placeholder="reason, research, transfer, compute (or *)" />
            </div>
            <div>
              <label htmlFor="m-ttl" className="octo-label">TTL (seconds)</label>
              <input id="m-ttl" className="octo-input font-mono" value={mTtl} onChange={(e) => setMTtl(e.target.value)} />
            </div>
            <button type="submit" className="octo-btn octo-btn-primary w-full" disabled={!canOperator || mandateBusy}>
              {mandateBusy ? 'Signing…' : 'Sign & Create Mandate'}
            </button>
            {!canOperator ? (
              <p className="text-[11px] text-muted">Creating mandates requires operator or admin role.</p>
            ) : null}
          </form>

          <section className="octo-card p-5 xl:col-span-7 space-y-3">
            <h2 className="text-base font-bold text-ink">Spending mandates</h2>
            {(ledger?.mandates ?? []).length === 0 ? (
              <EmptyState compact sticker="settled" title="No mandates yet" description="Create a bounded AP2 mandate to cap autonomous agent spend." />
            ) : (
              <div className="space-y-3">
                {ledger?.mandates.map((m) => {
                  const isRevoked = Boolean(m.revoked || m.status === 'revoked');
                  const isExpired = !isRevoked && isMandateExpired(m);
                  const usedPct = clampPct((m.spent_ukex / Math.max(1, m.max_total_ukex)) * 100);
                  return (
                    <div key={m.id} className="octo-inset p-4 space-y-2 text-xs">
                      <div className="flex items-center justify-between gap-2">
                        <div>
                          <div className="text-sm font-bold text-ink">{m.label}</div>
                          <div className="font-mono text-muted">{m.account_id} · per-tx {formatKex(m.max_per_tx_ukex)}</div>
                        </div>
                        <div className="flex items-center gap-2">
                          <StatusPill tone={isRevoked ? 'bad' : isExpired ? 'warn' : 'good'}>
                            {isRevoked ? 'Revoked' : isExpired ? 'Expired' : m.status || 'Active'}
                          </StatusPill>
                          {!isRevoked && !isExpired && canOperator ? (
                            <button type="button" className="octo-btn octo-btn-danger octo-btn-sm" onClick={() => setRevokeTarget(m)}>
                              Revoke
                            </button>
                          ) : null}
                        </div>
                      </div>
                      <div className="octo-meter">
                        <div className="octo-meter-fill bg-[var(--amber)]" style={{ width: `${usedPct}%` }} />
                      </div>
                      <div className="flex justify-between font-mono text-muted">
                        <span>{formatKex(m.spent_ukex)} / {formatKex(m.max_total_ukex)}</span>
                        <span>{m.allowed_categories.join(', ')}</span>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        </div>
      ) : null}

      {/* Journal & Proof */}
      {tab === 'journal' ? (
        <div className="space-y-4" {...tabPanelProps('exchange', 'journal')}>
          <div className="octo-card p-4 flex flex-wrap items-center justify-between gap-3">
            <div className="text-xs font-mono text-muted space-y-0.5">
              <div>
                Debits: <span className="text-ink">{formatKex(inv?.total_debits_ukex)}</span> · Credits:{' '}
                <span className="text-ink">{formatKex(inv?.total_credits_ukex)}</span>
              </div>
              <div>Head: {shortHash(inv?.head_hash, 14, 8)}</div>
            </div>
            <div className="flex flex-wrap gap-2">
              <button type="button" className="octo-btn octo-btn-teal" onClick={() => void handleVerify()}>
                <ShieldCheck className="h-4 w-4" />
                Verify Ledger
              </button>
              <button type="button" className="octo-btn octo-btn-primary" onClick={() => void handleExportAnchor()}>
                <Download className="h-4 w-4" />
                Export Merkle Anchor
              </button>
            </div>
          </div>

          {verifyRes ? (
            <div className="octo-card p-4 space-y-2">
              <h3 className="text-sm font-bold text-ink">Verification result</h3>
              <JsonBlock data={verifyRes} maxHeightClass="max-h-48" />
            </div>
          ) : null}

          {anchor ? (
            <div className="octo-card p-4 space-y-2">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h3 className="text-sm font-bold text-ink">Signed Merkle checkpoint anchor</h3>
                <div className="flex gap-2">
                  <CopyButton text={JSON.stringify(anchor, null, 2)} label="Copy JSON" />
                  <button
                    type="button"
                    className="octo-btn octo-btn-sm"
                    onClick={() => downloadJsonFile('octopai-merkle-anchor.json', anchor)}
                  >
                    <Download className="h-3.5 w-3.5" />
                    Download
                  </button>
                </div>
              </div>
              <JsonBlock data={anchor} maxHeightClass="max-h-60" />
            </div>
          ) : null}

          <section className="octo-card p-5 space-y-3">
            <h2 className="text-base font-bold text-ink">Immutable BLAKE3 journal</h2>
            <div className="octo-table-wrap">
              <table className="octo-table">
                <thead>
                  <tr>
                    <th>Seq</th>
                    <th>From → To</th>
                    <th>Amount</th>
                    <th>Memo</th>
                    <th>Hash</th>
                    <th>Time</th>
                  </tr>
                </thead>
                <tbody>
                  {(ledger?.entries ?? []).map((en) => (
                    <tr key={en.id}>
                      <td className="font-mono text-xs tabular">{en.seq ?? '—'}</td>
                      <td className="font-mono text-xs">
                        {en.from_account ?? en.debit_account ?? '—'} →{' '}
                        {en.to_account ?? en.credit_account ?? '—'}
                      </td>
                      <td className="font-mono text-xs font-bold tabular">
                        {formatKexCompact(en.amount_ukex)}
                      </td>
                      <td className="text-xs text-secondary max-w-xs truncate">{en.memo || '—'}</td>
                      <td className="font-mono text-xs text-muted">
                        {shortHash(en.entry_hash ?? en.hash, 10, 6)}
                      </td>
                      <td className="text-xs text-muted whitespace-nowrap">
                        {formatDateTime(en.created_at)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </section>
        </div>
      ) : null}

      {/* Publish product modal */}
      <Modal
        open={pubOpen}
        title="Publish value-add product"
        onClose={() => {
          setPubErr(null);
          setPubOpen(false);
        }}
      >
        <form onSubmit={handlePublish} className="space-y-3">
          {pubErr ? <ErrorBanner message={pubErr} /> : null}
          <div>
            <label htmlFor="pub-title" className="octo-label">Title</label>
            <input id="pub-title" className="octo-input" value={pTitle} onChange={(e) => setPTitle(e.target.value)} required />
          </div>
          <div>
            <label htmlFor="pub-summary" className="octo-label">Summary</label>
            <input id="pub-summary" className="octo-input" value={pSummary} onChange={(e) => setPSummary(e.target.value)} />
          </div>
          <div className="grid grid-cols-2 gap-3">
            <div>
              <label htmlFor="pub-cat" className="octo-label">Category</label>
              <input id="pub-cat" className="octo-input" value={pCategory} onChange={(e) => setPCategory(e.target.value)} />
            </div>
            <div>
              <label htmlFor="pub-arm" className="octo-label">Producer arm</label>
              <select id="pub-arm" className="octo-select" value={pArm} onChange={(e) => setPArm(e.target.value)}>
                {(arms.length ? arms : [{ id: 'arm-coral', name: 'Coral' }]).map((a) => (
                  <option key={a.id} value={a.id}>{a.name}</option>
                ))}
              </select>
            </div>
            <div>
              <label htmlFor="pub-price" className="octo-label">Base price (KEX)</label>
              <input id="pub-price" className="octo-input font-mono" value={pPriceKex} onChange={(e) => setPPriceKex(e.target.value)} />
            </div>
            <div>
              <label htmlFor="pub-tokens" className="octo-label">Compute tokens</label>
              <input id="pub-tokens" className="octo-input font-mono" value={pTokens} onChange={(e) => setPTokens(e.target.value)} />
            </div>
          </div>
          {products.length > 0 ? (
            <div>
              <span className="octo-label">Parent provenance lineage (optional, 5% royalty)</span>
              <div className="flex flex-wrap gap-1.5">
                {products.map((p) => {
                  const checked = pParents.includes(p.id);
                  return (
                    <button
                      key={p.id}
                      type="button"
                      aria-pressed={checked}
                      onClick={() =>
                        setPParents((prev) =>
                          checked ? prev.filter((x) => x !== p.id) : [...prev, p.id],
                        )
                      }
                      className={`octo-pill ${checked ? 'tone-indigo' : ''}`}
                    >
                      {p.title}
                    </button>
                  );
                })}
              </div>
            </div>
          ) : null}
          <div>
            <label htmlFor="pub-content" className="octo-label">Protected content</label>
            <textarea id="pub-content" className="octo-textarea" rows={4} value={pContent} onChange={(e) => setPContent(e.target.value)} required />
          </div>
          <div className="flex justify-end gap-2 pt-2">
            <button
              type="button"
              className="octo-btn"
              disabled={pubBusy}
              onClick={() => {
                setPubErr(null);
                setPubOpen(false);
              }}
            >
              Cancel
            </button>
            <button type="submit" className="octo-btn octo-btn-primary" disabled={pubBusy}>
              {pubBusy ? 'Publishing…' : 'Sign & Publish'}
            </button>
          </div>
        </form>
      </Modal>

      {/* x402 Challenge Modal */}
      <Modal
        open={Boolean(challengeModal)}
        title="HTTP 402 Payment Required (x402)"
        subtitle={challengeModal?.product.title}
        onClose={() => setChallengeModal(null)}
        maxWidthClass="max-w-xl"
      >
        {challengeModal ? (
          <div className="space-y-3 text-xs">
            <p className="text-secondary">
              The node returned a live HTTP 402 challenge. Pay with KEX from{' '}
              <span className="font-mono font-semibold text-ink">{buyerAccount}</span> to settle
              and receive a signed payment token.
            </p>
            <JsonBlock data={challengeModal.challenge} maxHeightClass="max-h-52" />
            {challengeModal.headerRaw ? (
              <div className="space-y-1">
                <div className="font-semibold text-muted">Decoded PAYMENT-REQUIRED header</div>
                <JsonBlock
                  data={decodeBase64Json(challengeModal.headerRaw) ?? challengeModal.headerRaw}
                  maxHeightClass="max-h-36"
                />
              </div>
            ) : null}
            <div className="flex justify-end gap-2 pt-2">
              <button type="button" className="octo-btn" onClick={() => setChallengeModal(null)}>
                Close
              </button>
              <button
                type="button"
                className="octo-btn"
                disabled={busyId === challengeModal.product.id}
                onClick={() => void handleTryAccess(challengeModal.product)}
              >
                Refresh Quote
              </button>
              <button
                type="button"
                className="octo-btn octo-btn-primary"
                disabled={!canAgent || busyId === challengeModal.product.id}
                onClick={() =>
                  void handlePurchase(
                    challengeModal.product,
                    challengeModal.challenge.accepts?.[0]?.nonce,
                  )
                }
              >
                Pay & Open
              </button>
            </div>
          </div>
        ) : null}
      </Modal>

      {/* Opened product content modal */}
      <Modal
        open={Boolean(openedModal)}
        title={openedModal?.title ?? 'Product'}
        subtitle="Verified access granted"
        onClose={() => setOpenedModal(null)}
        maxWidthClass="max-w-xl"
      >
        {openedModal ? (
          <div className="space-y-3 text-xs">
            <div className="octo-inset p-4 text-sm text-ink whitespace-pre-wrap leading-relaxed">
              {openedModal.content}
            </div>
            {openedModal.paymentToken ? (
              <div className="flex items-center justify-between gap-2 octo-panel p-2.5">
                <span className="font-mono truncate">Token: {shortHash(openedModal.paymentToken, 16, 8)}</span>
                <CopyButton text={openedModal.paymentToken} label="Copy token" />
              </div>
            ) : null}
            {openedModal.receipt ? (
              <JsonBlock data={openedModal.receipt} maxHeightClass="max-h-44" />
            ) : null}
          </div>
        ) : null}
      </Modal>

      <ConfirmModal
        open={Boolean(revokeTarget)}
        title="Revoke AP2 mandate?"
        description={
          revokeTarget ? `Stop all future spending under "${revokeTarget.label}"?` : ''
        }
        confirmLabel="Revoke mandate"
        danger
        busy={revokeBusy}
        onConfirm={() => void handleRevoke()}
        onCancel={() => setRevokeTarget(null)}
      />
    </div>
  );
}
