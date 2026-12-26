import { useState } from 'react';
import { failure, type Backend } from './backend';
import type { Choice, Theme } from './theme';
import { UpdateButton, type Update } from './update';

const THEMES: [Choice, string][] = [['system', 'Same as this computer'], ['dark', 'Dark'], ['light', 'Light']];

export function Settings({ backend, email, theme, update, onLeave }: { backend: Backend; email: string; theme: Theme; update: Update; onLeave?: () => void }) {
  const [asking, setAsking] = useState(false);
  const [leaving, setLeaving] = useState(false);
  const [note, setNote] = useState('');
  const leave = async () => {
    setLeaving(true);
    try {
      await backend.signOut();
      onLeave?.();
    } catch (e) {
      setNote(failure(e).message);
      setLeaving(false);
    }
  };
  return (
    <div className="narrow">
      <h1 className="title">Settings</h1>
      <h2>Account</h2>
      <div className="card group">
        <div className="setting"><span>Gmail</span><span className="value">{email}</span></div>
        {onLeave && !asking && (
          <div className="setting">
            <span>{backend.sample ? 'Use your own mail' : 'Sign out'}</span>
            <button className="quiet" onClick={() => (backend.sample ? onLeave() : setAsking(true))}>
              {backend.sample ? 'Connect Gmail' : 'Sign out'}
            </button>
          </div>
        )}
        {asking && (
          <div className="setting">
            <span>This removes your mail and your Google key from this computer. Gmail keeps everything. You need the key file to sign in again.</span>
            <span className="line">
              <button className="quiet danger" disabled={leaving} onClick={() => void leave()}>{leaving ? 'Signing out' : 'Sign out'}</button>
              <button className="quiet" disabled={leaving} onClick={() => setAsking(false)}>Cancel</button>
            </span>
          </div>
        )}
      </div>
      {note && <p role="alert" className="alert">{note}</p>}
      <h2>Appearance</h2>
      <div className="card group">
        <label className="setting">
          <span>Theme</span>
          <select value={theme.choice} onChange={(e) => theme.choose(e.target.value as Choice)}>
            {THEMES.map(([v, name]) => <option key={v} value={v}>{name}</option>)}
          </select>
        </label>
      </div>
      <h2>Privacy</h2>
      <div className="card group">
        <div className="setting"><span>Your mail</span><span className="value">On this computer and in Gmail</span></div>
        <div className="setting"><span>Sent to an AI</span><span className="value">Nothing</span></div>
      </div>
      {update.version && (
        <>
          <h2>Version</h2>
          <div className="card group">
            <div className="setting">
              <span>{update.ready ? `Ada ${update.ready} is ready` : `Ada ${update.version}`}</span>
              {update.ready ? (
                <UpdateButton update={update} className="quiet" />
              ) : (
                <button className="quiet" disabled={update.busy} onClick={update.look}>
                  {update.busy ? 'Checking' : 'Check for updates'}
                </button>
              )}
            </div>
          </div>
          {update.note && <p role="status" className={update.failed ? 'alert' : 'note'}>{update.note}</p>}
        </>
      )}
    </div>
  );
}
