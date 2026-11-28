import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { viteSingleFile } from 'vite-plugin-singlefile';

// `MANTRA_VIEWER_URL=http://127.0.0.1:PORT/TOKEN npm run dev` serves the viewer with live
// reload against the schema of a running Mantra (press Space d v there to get the URL).
const viewerUrl = process.env.MANTRA_VIEWER_URL;

export default defineConfig({
  plugins: [react(), viteSingleFile()],
  build: {
    target: 'es2022',
    cssCodeSplit: false,
    assetsInlineLimit: 100_000_000,
  },
  server: viewerUrl
    ? {
        proxy: {
          '/schema': { target: new URL(viewerUrl).origin, rewrite: () => `${new URL(viewerUrl).pathname}/schema` },
        },
      }
    : undefined,
});
