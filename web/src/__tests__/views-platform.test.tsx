import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { clearCsrfToken } from '../lib/api';
import { ExchangeView } from '../views/ExchangeView';
import { MemoryView } from '../views/MemoryView';
import { SandboxView } from '../views/SandboxView';
import { installFetchStub, jsonResponse, makeTestArms, TEST_USER } from './helpers';

describe('Memory, Sandbox, and Exchange views', () => {
  beforeEach(() => clearCsrfToken());

  it('creates, searches, pages, and deletes memories in MemoryView', async () => {
    const notify = vi.fn();
    const item = {
      id: 'mem-1',
      title: 'Quorum note',
      content: 'Six of eight validators required.',
      tier: 'working' as const,
      tags: ['bft'],
      salience: 0.8,
      created_at: '2026-12-16T03:00:00Z',
    };
    let items: typeof item[] = [];
    installFetchStub((url, init) => {
      if (url === '/api/v1/memory' && init?.method === 'GET') {
        return jsonResponse({
          items,
          stats: {
            working_count: items.length,
            working_tokens: items.length ? 30 : 0,
            working_budget_tokens: 4096,
            semantic_count: 0,
            archival_count: 0,
            total_count: items.length,
            archival_saved_bytes: 0,
            qdrant_bridge: 'not_configured',
          },
        });
      }
      if (url === '/api/v1/memory' && init?.method === 'POST') {
        items = [item];
        return jsonResponse({ item, evicted_to_semantic: ['old-1'] });
      }
      if (url === '/api/v1/memory/search') {
        return jsonResponse({
          results: [{ item, score: 0.91, cosine: 0.88, lexical: 0.95, hamming_similarity: 0.9 }],
          elapsed_us: 120,
          candidates_scanned: 1,
        });
      }
      if (url === '/api/v1/memory/mem-1/page') return jsonResponse({ item: { ...item, tier: 'archival' } });
      if (url === '/api/v1/memory/mem-1/delete') {
        items = [];
        return jsonResponse({ ok: true });
      }
      return jsonResponse({});
    });

    render(<MemoryView userRole="admin" onRefreshStatus={vi.fn()} notify={notify} />);
    expect(await screen.findByText('No memories stored yet')).toBeTruthy();
    expect(screen.getByText('Not configured')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Save Memory' }));
    expect(screen.getByText('Title and content are required.')).toBeTruthy();

    await userEvent.type(screen.getByLabelText('Title'), 'Quorum note');
    await userEvent.type(screen.getByLabelText('Content'), 'Six of eight validators required.');
    await userEvent.type(screen.getByLabelText(/Tags/), 'bft, edge');
    await userEvent.click(screen.getByRole('button', { name: 'Save Memory' }));
    expect(await screen.findByText('Quorum note')).toBeTruthy();

    await userEvent.click(screen.getByRole('button', { name: 'Page to Archival' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Paged to archival' })));

    await userEvent.type(screen.getByLabelText('Search memories'), 'quorum');
    await userEvent.click(screen.getByRole('button', { name: 'Search' }));
    expect(await screen.findByText('score 0.910')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Show all' }));

    await userEvent.click(screen.getByLabelText('Delete Quorum note'));
    await userEvent.click(screen.getByRole('button', { name: 'Delete memory' }));
    expect(await screen.findByText('No memories stored yet')).toBeTruthy();
  });

  it('executes built-in Wasm modules, shows out_of_fuel containment, and validates uploads', async () => {
    const notify = vi.fn();
    let runs: Array<Record<string, unknown>> = [];
    const modules = [
      { id: 'octo-math', name: 'octo-math', description: 'Math ops', builtin: true, size_bytes: 128, blake3: 'blake3:math1234', exports: [{ name: 'fibonacci', params: ['n: i32'], results: ['i64'] }] },
      { id: 'octo-spin-guard', name: 'octo-spin-guard', description: 'Loop trap', builtin: true, exports: ['infinite_loop(n: i32) -> i32'] },
    ];
    installFetchStub((url, init) => {
      if (url === '/api/v1/sandbox/modules') return jsonResponse({ modules, recent_runs: runs });
      if (url === '/api/v1/sandbox/execute') {
        const body = JSON.parse(String(init?.body)) as { module_id: string };
        const run =
          body.module_id === 'octo-spin-guard'
            ? { id: 'r2', module_id: 'octo-spin-guard', function: 'infinite_loop', args: [1], status: 'out_of_fuel', result: null, error_message: 'fuel exhausted', fuel_limit: 50000, fuel_consumed: 50000, memory_pages_limit: 4, elapsed_us: 320, created_at: '2026-12-16T03:00:00Z' }
            : { id: 'r1', module_id: 'octo-math', function: 'fibonacci', args: [20], status: 'ok', result: [6765], error_message: null, fuel_limit: 50000, fuel_consumed: 210, memory_pages_limit: 4, elapsed_us: 45, created_at: '2026-12-16T03:00:00Z' };
        runs = [run, ...runs];
        return jsonResponse({ run });
      }
      if (url === '/api/v1/sandbox/upload') {
        return jsonResponse({ id: 'custom-1', name: 'custom-1', description: 'Custom', exports: [] });
      }
      return jsonResponse({});
    });

    render(<SandboxView userRole="admin" onRefreshStatus={vi.fn()} notify={notify} />);
    expect(await screen.findByText('No runs yet')).toBeTruthy();

    // Invalid arg
    const arg = screen.getByLabelText('n: i32');
    await userEvent.clear(arg);
    await userEvent.type(arg, '3.5');
    await userEvent.click(screen.getByRole('button', { name: 'Run in Sandbox' }));
    expect(screen.getByText(/must be an integer/)).toBeTruthy();

    await userEvent.clear(arg);
    await userEvent.type(arg, '20');
    await userEvent.click(screen.getByRole('button', { name: 'Run in Sandbox' }));
    expect(await screen.findByText('Result: [6765]')).toBeTruthy();

    // Spin guard
    await userEvent.click(screen.getByText('octo-spin-guard'));
    expect(screen.getByText('Runaway trap test')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Run in Sandbox' }));
    expect(await screen.findByText('Contained · out of fuel')).toBeTruthy();

    // Upload validation: bad magic, oversized, valid
    const fileInput = screen.getByLabelText('Upload Wasm file');
    const badFile = new File([new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8])], 'bad.wasm');
    Object.defineProperty(badFile, 'arrayBuffer', { value: async () => new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]).buffer });
    fireEvent.change(fileInput, { target: { files: [badFile] } });
    expect(await screen.findByText(/Not a valid WebAssembly binary/)).toBeTruthy();

    const bigFile = new File([new Uint8Array(10)], 'big.wasm');
    Object.defineProperty(bigFile, 'size', { value: 300 * 1024 });
    fireEvent.change(fileInput, { target: { files: [bigFile] } });
    expect(await screen.findByText(/maximum allowed is 256 KiB/)).toBeTruthy();

    const goodBytes = new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]);
    const goodFile = new File([goodBytes], 'custom-1.wasm');
    Object.defineProperty(goodFile, 'arrayBuffer', { value: async () => goodBytes.buffer });
    fireEvent.change(fileInput, { target: { files: [goodFile] } });
    expect(await screen.findByText(/custom-1\.wasm/)).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Upload & Validate' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Uploaded custom-1' })));
  });

  it('covers ExchangeView marketplace, x402, transfers, mandates, and journal proof', async () => {
    const notify = vi.fn();
    let purchased = false;
    const prod = {
      id: 'prod-1',
      title: 'Edge BFT Brief',
      summary: 'Signed consensus notes',
      category: 'research',
      producer_arm_id: 'arm-coral',
      base_price_ukex: 1_500_000,
      compute_tokens: 800,
      content_hash: 'blake3:prodhash123456',
      parent_product_ids: ['prod-0'],
      created_at: '2026-12-16T03:00:00Z',
    };
    installFetchStub((url, init) => {
      if (url === '/api/v1/ledger/overview') {
        return jsonResponse({
          accounts: [
            { id: 'acct:operator', kind: 'user', balance_ukex: 100_000_000 },
            { id: 'acct:arm-coral', kind: 'arm', balance_ukex: 25_000_000 },
          ],
          entries: [
            { id: 'e1', seq: 1, from_account: 'acct:genesis-reserve', to_account: 'acct:operator', amount_ukex: 100_000_000, memo: 'genesis', entry_hash: 'blake3:e1111111111', created_at: '2026-12-16T02:55:00Z' },
          ],
          mandates: [
            { id: 'm1', label: 'Ops cap', account_id: 'acct:operator', max_total_ukex: 10_000_000, max_per_tx_ukex: 2_000_000, spent_ukex: 1_000_000, allowed_categories: ['research'], status: 'active', created_at: '2026-12-16T02:55:00Z' },
          ],
          escrows: [
            { id: 'esc-1', from_account: 'acct:operator', to_account: 'acct:arm-coral', amount_ukex: 1200, status: 'committed', created_at: '2026-12-16T03:00:00Z' },
          ],
          invariant: { balanced: true, total_debits_ukex: '100000000', total_credits_ukex: '100000000', entries_count: 1, head_hash: 'blake3:head123456', chain_valid: true },
        });
      }
      if (url === '/api/v1/marketplace/products' && init?.method === 'GET') return jsonResponse({ products: [prod] });
      if (url === '/api/v1/marketplace/products' && init?.method === 'POST') return jsonResponse({ product: { ...prod, id: 'prod-2', title: 'New Brief' } });
      if (url === '/api/v1/marketplace/products/prod-1/access') {
        if (!purchased) {
          return jsonResponse(
            {
              x402_version: 1,
              error: { code: 'payment_required', message: 'Payment required' },
              accepts: [{ scheme: 'kex-exact', network: 'keyexchange-fabric', max_amount_required_ukex: 1_500_000, pay_to: 'acct:arm-coral', resource: '/api/v1/marketplace/products/prod-1/access', nonce: 'n-1', expires_at: '2026-12-16T04:00:00Z' }],
            },
            402,
            { 'PAYMENT-REQUIRED': btoa('{"nonce":"n-1"}') },
          );
        }
        return jsonResponse({ product: prod, content: 'Full signed report', receipt: { id: 'rc-1' } });
      }
      if (url === '/api/v1/marketplace/products/prod-1/purchase') {
        const body = JSON.parse(String(init?.body ?? '{}')) as { x402_nonce?: string };
        expect(body.x402_nonce).toBe('n-1');
        purchased = true;
        return jsonResponse({
          receipt: { id: 'rc-1', royalty_ukex: 75_000 },
          payment_token: 'tok-x402-1234567890abcdef',
          content: 'Full signed report',
          entry: { id: 'e2', amount_ukex: 1_500_000, created_at: '2026-12-16T03:01:00Z' },
        });
      }
      if (url === '/api/v1/ledger/transfer') return jsonResponse({ entry: { id: 'e3', amount_ukex: 1_000_000, created_at: '2026-12-16T03:01:00Z' } });
      if (url === '/api/v1/ledger/mandates') return jsonResponse({ mandate: { id: 'm2', label: 'Nightly', max_total_ukex: 10_000_000 } });
      if (url === '/api/v1/ledger/mandates/m1/revoke') return jsonResponse({ ok: true });
      if (url === '/api/v1/ledger/verify') return jsonResponse({ valid: true, entries_checked: 1, head_hash: 'blake3:head123456' });
      if (url === '/api/v1/ledger/anchor') return jsonResponse({ merkle_root: 'blake3:root', pq_sig: 'mldsa65' });
      return jsonResponse({});
    });

    render(<ExchangeView user={TEST_USER} arms={makeTestArms()} onRefreshStatus={vi.fn()} notify={notify} />);
    expect(await screen.findByText('Edge BFT Brief')).toBeTruthy();

    // x402 challenge -> pay & open
    await userEvent.click(screen.getByRole('button', { name: 'Try x402 Access' }));
    expect(await screen.findByText('HTTP 402 Payment Required (x402)')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Pay & Open' }));
    expect(await screen.findByText('Full signed report')).toBeTruthy();
    await userEvent.click(screen.getByLabelText('Close dialog'));

    // Publish modal
    await userEvent.click(screen.getByRole('button', { name: 'Publish Product' }));
    await userEvent.type(screen.getByLabelText('Title'), 'New Brief');
    await userEvent.type(screen.getByLabelText('Protected content'), 'Body text');
    await userEvent.click(screen.getByRole('button', { name: 'Sign & Publish' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Product published' })));

    // Wallets & transfer
    await userEvent.click(screen.getByRole('tab', { name: 'Wallets & Transfers' }));
    expect(screen.getByText('committed')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Post Transfer' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Transfer settled' })));

    // Mandates create & revoke
    await userEvent.click(screen.getByRole('tab', { name: 'AP2 Mandates' }));
    await userEvent.type(screen.getByLabelText('Label'), 'Nightly');
    await userEvent.click(screen.getByRole('button', { name: 'Sign & Create Mandate' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'AP2 mandate signed' })));
    await userEvent.click(screen.getByRole('button', { name: 'Revoke' }));
    await userEvent.click(screen.getByRole('button', { name: 'Revoke mandate' }));
    await waitFor(() => expect(notify).toHaveBeenCalledWith(expect.objectContaining({ title: 'Mandate revoked' })));

    // Journal verify & anchor download
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
    await userEvent.click(screen.getByRole('tab', { name: 'Journal & Proof' }));
    await userEvent.click(screen.getByRole('button', { name: 'Verify Ledger' }));
    expect(await screen.findByText('Verification result')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Export Merkle Anchor' }));
    expect(await screen.findByText('Signed Merkle checkpoint anchor')).toBeTruthy();
    await userEvent.click(screen.getByRole('button', { name: 'Download' }));
    expect(clickSpy).toHaveBeenCalled();
  });
});
