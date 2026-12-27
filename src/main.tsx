import '@fontsource-variable/geist';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { inApp } from './backend';
import './app.css';

// The title bar of Windows is part of the space above the screen, so the screen adds less of its own.
if (inApp && /win/i.test(navigator.platform)) document.documentElement.dataset.bar = 'above';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
