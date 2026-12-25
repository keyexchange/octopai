/// <reference types="vitest/config" />
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';

const backendTarget = 'http://127.0.0.1:8080';

const proxyConfig = {
  '/api/v1/voice/ws': {
    target: backendTarget,
    ws: true,
    changeOrigin: false,
  },
  '/api': {
    target: backendTarget,
    changeOrigin: false,
  },
  '/mcp': {
    target: backendTarget,
    changeOrigin: false,
  },
  '/a2a': {
    target: backendTarget,
    changeOrigin: false,
  },
  '/.well-known': {
    target: backendTarget,
    changeOrigin: false,
  },
  '/healthz': {
    target: backendTarget,
    changeOrigin: false,
  },
  '/readyz': {
    target: backendTarget,
    changeOrigin: false,
  },
  '/metrics': {
    target: backendTarget,
    changeOrigin: false,
  },
  '/docs': {
    target: backendTarget,
    changeOrigin: false,
  },
};

export default defineConfig({
  base: '/',
  plugins: [react(), tailwindcss()],
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    proxy: proxyConfig,
  },
  preview: {
    host: '127.0.0.1',
    port: 4173,
    proxy: proxyConfig,
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
    target: 'es2022',
    assetsInlineLimit: 0,
    rollupOptions: {
      output: {
        manualChunks: {
          vendor: ['react', 'react-dom'],
          icons: ['lucide-react'],
        },
      },
    },
  },
  test: {
    globals: true,
    environment: 'jsdom',
    setupFiles: ['./src/__tests__/setup.ts'],
    include: ['src/__tests__/**/*.test.{ts,tsx}'],
    css: false,
    coverage: {
      provider: 'v8',
      reporter: ['text', 'json-summary', 'lcov'],
      reportsDirectory: './coverage',
      include: ['src/**/*.{ts,tsx}'],
      exclude: ['src/__tests__/**', 'src/main.tsx', 'src/vite-env.d.ts'],
      thresholds: {
        statements: 90,
        branches: 82,
        functions: 84,
        lines: 92,
      },
    },
  },
});
