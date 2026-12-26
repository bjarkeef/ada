import { useEffect, useRef } from 'react';
import { AdaFace } from './Ada';
import type { AdaState, Row } from './backend';
import { shortDate } from './dates';
import { Done } from './Done';
import { Acts, Line, type RowActions } from './Inbox';
import { status, type Group } from './sorting';

type Props = RowActions & {
  needs: Row[];
  groups: Group[];
  ada: AdaState;
  /** The group whose mails show, if any. */
  open: string;
  onGroup(kind: string): void;
  onArchiveAll(rows: Row[]): void;
  /** Counts through the mails that need you and then the open group. */
  selected: number;
  moved: number;
  /** False until Gmail has answered once. */
  ready: boolean;
  recap: string;
};

const initials = (name: string) => {
  const words = name.replace(/[^\p{L}\p{N} ]/gu, ' ').split(' ').filter(Boolean);
  return ((words[0]?.[0] ?? '') + (words.length > 1 ? words[words.length - 1][0] : '')).toUpperCase();
};

export function Today({ needs, groups, ada, open, onGroup, onArchiveAll, selected, moved, ready, recap, ...actions }: Props) {
  const all = useRef<HTMLDivElement>(null);
  const latest = useRef<RowActions>(actions);
  latest.current = actions;
  useEffect(() => {
    if (moved) all.current?.querySelector('[data-on=true]')?.scrollIntoView({ block: 'nearest' });
  }, [moved]);

  const sorting = ada.unsorted > 0 && ada.hasKey && !ada.notSorted;
  const nothing = !needs.length;
  const over = nothing && ready && !ada.unsorted;
  return (
    <div className="today" ref={all}>
      {over ? (
        <Done title={recap ? 'You are done for today' : 'Nothing needs you right now'} text={recap || (groups.length ? 'The rest is sorted below.' : 'New mail that needs you shows up here.')} />
      ) : (
        <header>
          <h1>{nothing ? 'Today' : `${needs.length} ${needs.length === 1 ? 'mail needs' : 'mails need'} you`}</h1>
        </header>
      )}
      {ada.unsorted > 0 && (
        <p className="sorting" role="status">
          {sorting && <AdaFace size={20} mood="thinking" />}
          {sorting ? `Ada is sorting ${ada.unsorted} more` : `${ada.unsorted} not sorted yet. ${ada.notSorted ?? 'This computer has no Claude key. Add one in Settings, or let your other computer sort.'}`}
        </p>
      )}
      {!nothing && (
        <section aria-label="Needs you">
          {needs.map((row, i) => {
            const { name, color } = status(row);
            const line = row.sorted?.line;
            return (
              <div key={row.id} className="row need" data-row={row.id} data-on={i === selected} onMouseMove={(e) => (e.movementX || e.movementY) && i !== selected && actions.onSelect(row)}>
                <button className="r" onClick={() => actions.onOpen(row)} onFocus={() => actions.onSelect(row)}>
                  <span className="initials" aria-hidden="true">{initials(row.sender)}</span>
                  <span className="what">
                    <span className="cut ask">{line || row.subject}</span>
                    <span className="cut quieter">{line ? `${row.sender}, ${row.subject}` : row.sender}</span>
                  </span>
                  {row.starred && <span className="tag">Starred</span>}
                  <span className="status" style={{ color }}>{name}</span>
                  <span className="when">{shortDate(row.date)}</span>
                </button>
                <Acts row={row} latest={latest} />
              </div>
            );
          })}
        </section>
      )}
      {groups.length > 0 && (
        <section aria-label="Sorted for you">
          <h2>Sorted for you</h2>
          {groups.map((g) => (
            <div key={g.kind}>
              <div className="sorted">
                <button className="r" aria-expanded={open === g.kind} onClick={() => onGroup(open === g.kind ? '' : g.kind)}>
                  <span className="name">{g.name}<span className="count"> {g.rows.length}</span></span>
                  <span className="cut quieter">{g.rows.map((r) => r.sorted?.line || r.subject).join('. ')}</span>
                </button>
                <button className="quiet" onClick={() => onArchiveAll(g.rows)}>Archive {g.rows.length > 1 ? 'all' : ''}</button>
              </div>
              {open === g.kind && (
                <div className="opened">
                  {g.rows.map((row, i) => <Line key={row.id} row={row} on={needs.length + i === selected} latest={latest} tags={[]} />)}
                </div>
              )}
            </div>
          ))}
        </section>
      )}
    </div>
  );
}
