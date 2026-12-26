// OctopAI v2.0.0 — Animated sticker toast notifications
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { X } from 'lucide-react';
import { stickerSrc, toneClass, type Tone } from '../lib/format';
import type { StickerName } from '../lib/types';

export interface ToastItem {
  id: string;
  title: string;
  message?: string;
  tone: Tone;
  sticker?: StickerName;
}

export type NotifyFn = (input: Omit<ToastItem, 'id'>) => void;

interface ToastHostProps {
  toasts: ToastItem[];
  onDismiss: (id: string) => void;
}

export function ToastHost({ toasts, onDismiss }: ToastHostProps) {
  return (
    <div
      className="fixed bottom-4 right-4 z-50 flex w-[min(380px,calc(100vw-2rem))] flex-col gap-2.5 pointer-events-none"
      aria-live="polite"
      aria-label="Notifications"
    >
      {toasts.map((t) => (
        <div
          key={t.id}
          role={t.tone === 'bad' ? 'alert' : 'status'}
          className="octo-float octo-modal-enter pointer-events-auto flex items-start gap-3 p-3.5"
        >
          {t.sticker ? (
            <img
              src={stickerSrc(t.sticker)}
              alt=""
              width={38}
              height={38}
              className="h-9.5 w-9.5 shrink-0 rounded-xl"
            />
          ) : (
            <span
              className={`mt-1.5 h-2.5 w-2.5 shrink-0 rounded-full border ${toneClass(t.tone)}`}
              aria-hidden="true"
            />
          )}
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <p className="text-sm font-semibold text-ink leading-snug">{t.title}</p>
            </div>
            {t.message ? (
              <p className="mt-0.5 text-xs text-muted leading-relaxed break-words">{t.message}</p>
            ) : null}
          </div>
          <button
            type="button"
            onClick={() => onDismiss(t.id)}
            className="octo-btn-ghost rounded-lg p-1 text-muted hover:text-ink"
            aria-label="Dismiss notification"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
      ))}
    </div>
  );
}
