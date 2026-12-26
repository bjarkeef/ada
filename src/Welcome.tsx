import { useState } from 'react';
import { AdaFace } from './Ada';
import { failure, gmail, openLink } from './backend';
import { UpdateButton, type Update } from './update';

const KEY_PAGE = 'https://console.cloud.google.com/auth/overview/personal';
const API_PAGE = 'https://console.cloud.google.com/flows/enableapi?apiid=gmail.googleapis.com,drive.googleapis.com';

/** Reads the file Google hands out for a desktop key. */
export function readKey(text: string): { id: string; secret: string } | null {
  try {
    const k = JSON.parse(text).installed;
    return typeof k?.client_id === 'string' && typeof k?.client_secret === 'string'
      ? { id: k.client_id, secret: k.client_secret }
      : null;
  } catch {
    return null;
  }
}

export function Welcome({ onSignedIn, onSample, update }: { onSignedIn(): void; onSample(): void; update: Update }) {
  const [id, setId] = useState('');
  const [secret, setSecret] = useState('');
  const [note, setNote] = useState('');
  const [waiting, setWaiting] = useState(false);

  const choose = async (file?: File) => {
    if (!file) return;
    const key = readKey(await file.text());
    if (key) {
      setId(key.id);
      setSecret(key.secret);
      setNote('');
    } else setNote('That is not a key file for a desktop app. Look for a file whose name starts with client_secret.');
  };

  const signIn = async () => {
    setWaiting(true);
    setNote('');
    try {
      await gmail.signIn({ id, secret });
      onSignedIn();
    } catch (e) {
      const f = failure(e);
      setNote(f.kind === 'cancelled' ? '' : f.message);
    } finally {
      setWaiting(false);
    }
  };

  return (
    <main className="alone">
      <div className="welcome">
        <AdaFace size={56} mood={waiting ? 'thinking' : 'calm'} />
        <h1>Connect your Gmail</h1>
        <p className="lead">
          Ada talks to Gmail straight from this computer, with a Google key that belongs to you. You make the key once.
        </p>
        <ol className="card steps">
          <li>
            <div>
              <b>Make your key</b>
              <p>Pick Desktop app, press Continue, then Download JSON. Google shows the key only once, so keep the file.</p>
            </div>
            <button className="quiet" onClick={() => openLink(KEY_PAGE)}>Open Google</button>
          </li>
          <li>
            <div>
              <b>Turn on Gmail and Google Drive for it</b>
              <p>Choose the same project, then press Enable. Ada uses Drive only for a hidden file of its own, which keeps your computers alike.</p>
            </div>
            <button className="quiet" onClick={() => openLink(API_PAGE)}>Open Google</button>
          </li>
          <li>
            <div>
              <b>Give the key to Ada</b>
              <p>It is kept in this computer's password store.</p>
            </div>
            <label className="quiet file">
              Choose file
              <input type="file" accept=".json,application/json" onChange={(e) => void choose(e.target.files?.[0])} />
            </label>
          </li>
          <li className="fields">
            <input aria-label="Client ID" placeholder="Client ID" value={id} onChange={(e) => setId(e.target.value)} spellCheck={false} />
            <input aria-label="Client secret" placeholder="Client secret" type="password" value={secret} onChange={(e) => setSecret(e.target.value)} />
          </li>
        </ol>
        {note && <p role="alert" className="alert">{note}</p>}
        {update.failed && <p role="alert" className="alert">{update.note}</p>}
        <div className="line">
          {waiting ? (
            <>
              <span role="status">Finish signing in in your browser.</span>
              <button className="quiet" onClick={() => void gmail.cancelSignIn()}>Cancel</button>
            </>
          ) : (
            <>
              <button className="primary" disabled={!id.trim() || !secret.trim()} onClick={() => void signIn()}>Sign in with Google</button>
              <button className="quiet soft" onClick={onSample}>Try with sample mail</button>
              <UpdateButton update={update} className="quiet soft" />
            </>
          )}
        </div>
      </div>
    </main>
  );
}
