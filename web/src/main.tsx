import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <main>
      <h1>rust-gon</h1>
      <p>URL Shortener</p>
    </main>
  </StrictMode>,
);
