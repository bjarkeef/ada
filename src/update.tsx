import { getVersion } from '@tauri-apps/api/app';
import { invoke } from '@tauri-apps/api/core';
import { useCallback, useEffect, useState } from 'react';
import { failure, inApp } from './backend';

const EVERY = 6 * 60 * 60_000;

export type Update = {
  /** The running version. Empty outside the app window. */
  version: string;
  /** A newer version that is fetched and waits for a restart. */
  ready: string | null;
  busy: boolean;
  note: string;
  failed: boolean;
  look(): void;
  install(): void;
};

/** Ada fetches new versions by itself and says so only once one is ready. Failures show only after a click. */
export function useUpdate(): Update {
  const [version, setVersion] = useState('');
  const [ready, setReady] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState('');
  const [failed, setFailed] = useState(false);

  const say = (text: string, bad = false) => {
    setNote(text);
    setFailed(bad);
  };
  const look = useCallback(async (asked: boolean) => {
    if (asked) {
      setBusy(true);
      say('');
    }
    try {
      const found = await invoke<string | null>('look_for_update');
      setReady(found);
      if (asked && !found) say('This is the newest version.');
    } catch (e) {
      if (asked) say(failure(e).message, true);
    } finally {
      if (asked) setBusy(false);
    }
  }, []);
  const install = async () => {
    setBusy(true);
    say('');
    try {
      await invoke('install_update');
    } catch (e) {
      say(failure(e).message, true);
      setBusy(false);
    }
  };

  useEffect(() => {
    if (!inApp) return;
    void getVersion().then(setVersion);
    void look(false);
    const timer = setInterval(() => void look(false), EVERY);
    return () => clearInterval(timer);
  }, [look]);

  return { version, ready, busy, note, failed, look: () => void look(true), install: () => void install() };
}

export function UpdateButton({ update, className }: { update: Update; className: string }) {
  if (!update.ready) return null;
  return (
    <button className={className} disabled={update.busy} onClick={update.install}>
      {update.busy ? 'Restarting' : 'Restart to update'}
    </button>
  );
}
