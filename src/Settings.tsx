import { useCallback, useEffect, useState } from 'react';
import { failure, openLink, type AdaState, type Backend } from './backend';
import type { Choice, Theme } from './theme';
import { UpdateButton, type Update } from './update';

const KEYS = 'https://platform.claude.com/settings/keys';
const OLLAMA = 'https://ollama.com/download';
const DRIVE = 'https://console.cloud.google.com/apis/library/drive.googleapis.com';
/** Rough costs of sorting 100 ordinary mails, worked out from the prices per token in December 2026. */
const MODELS = [
  ['claude-opus-5-6', 'Opus 5.6, best, about $1 per 100 mails'],
  ['claude-sonnet-5-6', 'Sonnet 5.6, about $0.50 per 100 mails'],
  ['claude-haiku-5-5', 'Haiku 5.5, cheapest, about $0.05 per 100 mails'],
];

const THEMES: [Choice, string][] = [['system', 'Same as this computer'], ['dark', 'Dark'], ['light', 'Light']];

type Props = {
  backend: Backend;
  email: string;
  theme: Theme;
  update: Update;
  ada: AdaState | null;
  /** Reads how Ada is set up again, after a change here. */
  onAda(): Promise<void>;
  onLeave?: () => void;
};

export function Settings({ backend, email, theme, update, ada, onAda, onLeave }: Props) {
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
      {ada && <Sorting backend={backend} ada={ada} onAda={onAda} />}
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
        <div className="setting"><span>Read by an AI</span><span className="value">{!ada?.sorts || backend.sample ? 'Nothing' : ada.local ? 'New mail, on your own computer' : 'New mail, sent to Claude'}</span></div>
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

/** What Ada may do with new mail, and how it stays the same on every computer. */
function Sorting({ backend, ada, onAda }: { backend: Backend; ada: AdaState; onAda(): Promise<void> }) {
  const [key, setKey] = useState('');
  const [busy, setBusy] = useState('');
  const [note, setNote] = useState('');
  const run = async (what: string, change: () => Promise<void>) => {
    setBusy(what);
    setNote('');
    try {
      await change();
      setKey('');
    } catch (e) {
      const f = failure(e);
      if (f.kind !== 'cancelled') setNote(f.message);
    }
    await onAda();
    setBusy('');
  };
  const model = MODELS.some(([id]) => id === ada.model) ? MODELS : [[ada.model, ada.model], ...MODELS];
  return (
    <>
      <h2>Ada</h2>
      <div className="card group">
        <div className="setting">
          <span id="sorts">Sort new mail</span>
          <button className="sw" role="switch" aria-checked={ada.sorts} aria-labelledby="sorts" disabled={!!busy} onClick={() => void run('sort', () => backend.setSorting(!ada.sorts))} />
        </div>
        {!backend.sample && (
          <label className="setting">
            <span>Sort with</span>
            <select value={ada.local ? 'ollama' : 'claude'} disabled={!!busy} onChange={(e) => void run('local', () => backend.setLocal(e.target.value === 'ollama'))}>
              <option value="claude">Claude</option>
              <option value="ollama">Ollama, on your own computer</option>
            </select>
          </label>
        )}
        {!backend.sample && ada.local && <Local backend={backend} picked={ada.localModel ?? ''} busy={!!busy} onPick={(m) => void run('model', () => backend.setLocalModel(m))} />}
        {!backend.sample && !ada.local && (
          <>
            {ada.hasKey ? (
              <div className="setting">
                <span>Claude key</span>
                <span className="line">
                  <span className="value">Kept on this computer</span>
                  <button className="quiet" disabled={!!busy} onClick={() => void run('key', () => backend.setClaudeKey(''))}>Remove</button>
                </span>
              </div>
            ) : (
              <form
                className="setting"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (key.trim() && !busy) void run('key', () => backend.setClaudeKey(key));
                }}
              >
                <input type="password" aria-label="Claude key" placeholder="Claude key" value={key} onChange={(e) => setKey(e.target.value)} autoComplete="off" />
                {key.trim() ? (
                  <button className="quiet" disabled={!!busy}>{busy === 'key' ? 'Checking' : 'Save'}</button>
                ) : (
                  <button type="button" className="quiet" onClick={() => openLink(KEYS)}>Get a key</button>
                )}
              </form>
            )}
            <label className="setting">
              <span>Model</span>
              <select value={ada.model} disabled={!!busy} onChange={(e) => void run('model', () => backend.setModel(e.target.value))}>
                {model.map(([id, name]) => <option key={id} value={id}>{name}</option>)}
              </select>
            </label>
          </>
        )}
      </div>
      {(note || ada.notSorted) && <p role="alert" className="alert">{note || ada.notSorted}</p>}
      <p className="note">
        {backend.sample
          ? 'The sample mail is already sorted, and nothing is sent. With your own mail, you choose what sorts it: Claude, or a model on your own computer.'
          : ada.local
            ? 'While this is on, a model in Ollama on this computer reads new inbox mail, starting with the last 7 days. The mail is not sent anywhere. Your other computers get the result and follow this choice, but each picks its own model.'
            : 'While this is on, Ada sends new inbox mail to Anthropic, the company behind Claude: who it is from and to, the subject, the names of attached files, whether you wrote before, and the text of the newest message. It starts with the last 7 days. Anthropic keeps what it gets from Opus 5.6 for 30 days and does not train on it without your permission. The costs are estimates and go on the bill for your key.'}
      </p>
      {!backend.sample && (
        <>
          <h2>Your other computers</h2>
          <div className="card group">
            <div className="setting">
              <span>Keep Later and these settings alike</span>
              {ada.matches ? (
                ada.notMatched ? <button className="quiet" onClick={() => openLink(DRIVE)}>Open Google</button> : <span className="value">On</span>
              ) : (
                <button className="quiet" disabled={!!busy} onClick={() => void run('google', () => backend.signIn(null))}>{busy === 'google' ? 'Finish in your browser' : 'Sign in again'}</button>
              )}
            </div>
          </div>
          {ada.matches && ada.notMatched && <p role="alert" className="alert">{ada.notMatched}</p>}
          <p className="note">
            {ada.matches
              ? 'Ada keeps this in a hidden file of its own in your Google Drive. It cannot see your other files. The Claude key stays on this computer.'
              : 'Ada needs your permission to keep a hidden file of its own in your Google Drive. It cannot see your other files.'}
          </p>
        </>
      )}
    </>
  );
}

/** Picks the model in Ollama. */
function Local({ backend, picked, busy, onPick }: { backend: Backend; picked: string; busy: boolean; onPick(model: string): void }) {
  const [models, setModels] = useState<{ name: string; size: number }[] | null>(null);
  const [problem, setProblem] = useState('');
  const look = useCallback(async () => {
    setModels(null);
    setProblem('');
    try {
      setModels(await backend.localModels());
    } catch (e) {
      setProblem(failure(e).message);
    }
  }, [backend]);
  useEffect(() => void look(), [look]);
  if (!models && !problem) return <div className="setting"><span>Model</span><span className="value">Asking Ollama</span></div>;
  if (!models?.length) {
    return (
      <div className="setting">
        <span>{problem || 'Ollama has no model yet. A good first one is gemma4:e4b. To get it, run: ollama pull gemma4:e4b'}</span>
        <span className="line">
          {problem && <button className="quiet" onClick={() => openLink(OLLAMA)}>Get Ollama</button>}
          <button className="quiet" onClick={() => void look()}>Try again</button>
        </span>
      </div>
    );
  }
  const gone = picked && !models.some((m) => m.name === picked);
  return (
    <label className="setting">
      <span>Model on this computer</span>
      <select value={picked} disabled={busy} onChange={(e) => onPick(e.target.value)}>
        <option value="">None</option>
        {gone && <option value={picked}>{picked}, no longer in Ollama</option>}
        {models.map((m) => <option key={m.name} value={m.name}>{m.name}, {(m.size / 1e9).toFixed(1)} GB</option>)}
      </select>
    </label>
  );
}
