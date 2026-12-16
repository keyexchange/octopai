// OctopAI v1.0.0 — Studio Entrypoint
// Author: Prof Ash (ash@keyexchange.com) — Apache-2.0

import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './index.css';
import { App } from './App';

const rootEl = document.getElementById('root');
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
