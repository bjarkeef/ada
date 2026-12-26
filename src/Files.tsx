import { useState } from 'react';
import type { Attachment } from './backend';

export type OnFile = (message: string, file: Attachment, open: boolean) => Promise<void>;

export function fileSize(bytes: number): string {
  if (!bytes) return '';
  if (bytes < 1_000_000) return `${Math.max(1, Math.round(bytes / 1000))} KB`;
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

export function Files({ message, files, onFile }: { message: string; files: Attachment[]; onFile: OnFile }) {
  const [busy, setBusy] = useState(-1);
  const get = async (i: number, open: boolean) => {
    setBusy(i);
    await onFile(message, files[i], open);
    setBusy(-1);
  };
  return (
    <ul className="files" aria-label="Files">
      {files.map((f, i) => (
        <li key={i}>
          <span className="cut" title={f.name}>{f.name}</span>
          <span className="time">{busy === i ? 'Getting it' : f.part === null ? 'Only in Gmail for now' : fileSize(f.size)}</span>
          {f.part !== null && (
            <span className="line">
              {f.opens && <button className="quiet" aria-label={`Open ${f.name}`} disabled={busy >= 0} onClick={() => void get(i, true)}>Open</button>}
              <button className="quiet" aria-label={`Save ${f.name}`} disabled={busy >= 0} onClick={() => void get(i, false)}>Save</button>
            </span>
          )}
        </li>
      ))}
    </ul>
  );
}
