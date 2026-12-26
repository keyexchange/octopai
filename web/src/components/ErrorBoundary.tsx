// OctopAI v2.0.0 — Top-level React ErrorBoundary for runtime crash recovery
// Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml) — Apache-2.0

import { Component, type ErrorInfo, type ReactNode } from 'react';
import { AlertTriangle, RefreshCw } from 'lucide-react';

interface ErrorBoundaryProps {
  children: ReactNode;
}

interface ErrorBoundaryState {
  error: Error | null;
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error('OctopAI Studio rendering error:', error, info.componentStack);
  }

  handleReload = (): void => {
    window.location.reload();
  };

  render(): ReactNode {
    if (this.state.error) {
      return (
        <div className="min-h-screen flex items-center justify-center p-6">
          <div role="alert" className="octo-card max-w-md w-full p-6 space-y-4">
            <div className="flex items-start gap-3">
              <AlertTriangle className="h-5 w-5 text-[var(--rose)] shrink-0 mt-0.5" />
              <div className="space-y-1 min-w-0">
                <h1 className="font-display text-lg font-bold text-ink">
                  Something went wrong
                </h1>
                <p className="text-xs text-muted leading-relaxed">
                  The Studio hit an unexpected display error. Reload to reconnect to your node.
                </p>
              </div>
            </div>
            {this.state.error.message ? (
              <pre className="octo-inset p-3 text-xs font-mono text-secondary whitespace-pre-wrap break-words max-h-36 overflow-auto">
                {this.state.error.message}
              </pre>
            ) : null}
            <button
              type="button"
              onClick={this.handleReload}
              className="octo-btn octo-btn-primary w-full"
            >
              <RefreshCw className="h-4 w-4" />
              Reload Studio
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}
