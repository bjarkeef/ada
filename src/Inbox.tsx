import { memo, useEffect, useRef } from 'react';
import type { Row } from './backend';
import { shortDate } from './dates';
import { Done } from './Done';

export type Older = 'ready' | 'busy' | 'failed';

type Props = {
  rows: Row[] | null;
  /** True until Gmail has answered once, so an empty list is not mistaken for a clear inbox. */
  waiting: boolean;
  /** Set while Gmail has older mail than the list shows. */
  older: Older | null;
  heldUp: boolean;
  selected: number;
  cleared: number;
  onSelect(i: number): void;
  onOpen(row: Row): void;
  onArchive(row: Row): void;
  onOlder(): void;
};

export function Inbox({ rows, waiting, older, heldUp, selected, cleared, onSelect, onOpen, onArchive, onOlder }: Props) {
  const list = useRef<HTMLDivElement>(null);
  const latest = useRef({ onSelect, onOpen, onArchive });
  latest.current = { onSelect, onOpen, onArchive };
  useEffect(() => {
    list.current?.children[selected]?.scrollIntoView({ block: 'nearest' });
  }, [selected]);

  if (!rows) return null;
  if (!rows.length && !older && !waiting) return <Done cleared={cleared} />;
  return (
    <div className="wide">
      <h1 className="title">Inbox</h1>
      {!rows.length && !older && <p className="empty">Getting your newest conversations.</p>}
      <div ref={list}>
        {rows.map((row, i) => <Line key={row.id} row={row} i={i} on={i === selected} latest={latest} />)}
      </div>
      {older && <End state={older} heldUp={heldUp} length={rows.length} onOlder={onOlder} />}
    </div>
  );
}

type LineProps = { row: Row; i: number; on: boolean; latest: { current: Pick<Props, 'onSelect' | 'onOpen' | 'onArchive'> } };

/** Kept apart so that moving through a long list only redraws the two lines that change. */
const Line = memo(
  function Line({ row, i, on, latest }: LineProps) {
    return (
      <div
        className="row"
        data-on={on}
        // Only a real move selects, so rows sliding under a still pointer do not steal the selection.
        onMouseMove={(e) => (e.movementX || e.movementY) && !on && latest.current.onSelect(i)}
      >
        <button className="r" onClick={() => latest.current.onOpen(row)} onFocus={() => latest.current.onSelect(i)} data-unread={row.unread}>
          <span className="cut sender">
            {row.sender}
            {row.count > 1 && <span className="count"> {row.count}</span>}
          </span>
          <span className="cut what"><span className="subject">{row.subject}</span><span className="snippet">{row.snippet}</span></span>
          <span className="when">{shortDate(row.date)}</span>
          {row.unread && <span className="hidden">Unread</span>}
        </button>
        <button className="act" tabIndex={-1} onClick={() => latest.current.onArchive(row)}>Archive <span className="key">E</span></button>
      </div>
    );
  },
  // Every load makes new row objects, so compare what they say.
  (a, b) => a.i === b.i && a.on === b.on && (Object.keys(a.row) as (keyof Row)[]).every((k) => a.row[k] === b.row[k]),
);

/** The end of the list. Coming close to it brings in older mail. */
function End({ state, heldUp, length, onOlder }: { state: Older; heldUp: boolean; length: number; onOlder(): void }) {
  const end = useRef<HTMLParagraphElement>(null);
  const get = useRef(onOlder);
  get.current = onOlder;
  useEffect(() => {
    if (state !== 'ready' || !end.current) return;
    const watch = new IntersectionObserver((seen) => seen.some((s) => s.isIntersecting) && get.current(), {
      root: end.current.closest('main'),
      rootMargin: '0px 0px 600px',
    });
    watch.observe(end.current);
    return () => watch.disconnect();
  }, [state, length]);
  return (
    <p className="empty end" ref={end} role="status">
      {state === 'failed' ? (
        <>Older mail could not be loaded.<button className="quiet" onClick={onOlder}>Try again</button></>
      ) : heldUp ? (
        'Google limits how much Ada can fetch per minute. The rest comes by itself.'
      ) : (
        'Getting older mail'
      )}
    </p>
  );
}
