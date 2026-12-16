import { defineConfig } from 'vitest/config';
import { loadEnv } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, '.', '');

  return {
    base: '/app/',
    plugins: [react()],
    server: {
      host: '0.0.0.0',
      port: 80,
      allowedHosts: true,
      watch: {
        usePolling: env.CHOKIDAR_USEPOLLING === 'true',
      },
      proxy: {
        '/urls': 'http://localhost:80',
        '/auth': 'http://localhost:80',
        '/api-keys': 'http://localhost:80',
      },
    },
    test: {
      environment: 'jsdom',
      globals: true,
      setupFiles: ['./src/test/setup.ts'],
    },
  };
});
