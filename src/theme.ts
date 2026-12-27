import { useEffect, useState } from 'react';
import { colorFrame } from './backend';

export type Choice = 'system' | 'dark' | 'light';
export type Theme = { choice: Choice; dark: boolean; choose(c: Choice): void };

const system = window.matchMedia('(prefers-color-scheme: dark)');

function saved(): Choice {
  try {
    const c = localStorage.getItem('theme');
    if (c === 'dark' || c === 'light') return c;
  } catch {
    // Storage can be closed off when the screens run inside another page.
  }
  return 'system';
}

export function useTheme(): Theme {
  const [choice, setChoice] = useState<Choice>(saved);
  const [systemDark, setSystemDark] = useState(system.matches);
  useEffect(() => {
    const update = () => setSystemDark(system.matches);
    system.addEventListener('change', update);
    return () => system.removeEventListener('change', update);
  }, []);
  const dark = choice === 'system' ? systemDark : choice === 'dark';
  useEffect(() => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    const colors = getComputedStyle(document.documentElement);
    colorFrame(choice === 'system' ? null : dark, colors.getPropertyValue('--canvas').trim(), colors.getPropertyValue('--hairline').trim());
  }, [choice, dark]);
  return {
    choice,
    dark,
    choose(c) {
      setChoice(c);
      try {
        localStorage.setItem('theme', c);
      } catch {
        // The choice then lasts until the window closes.
      }
    },
  };
}
