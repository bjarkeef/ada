import { memo, useEffect, useLayoutEffect, useRef, type RefObject } from 'react';
import type { Label, Row } from './backend';
import { shortDate } from './dates';
import { Done } from './Done';
import { backOn } from './later';

export type Older = 'ready' | 'busy' | 'failed';

/** What can be done with a line, in any list. */
export type RowActions = {
  onSelect(row: Row): void;
  onOpen(row: Row): void;
  onArchive(row: Row): void;
  onLater(row: Row): void;
};

export type Filter = 'all' | 'needs' | 'starred' | 'later';
const FILTERS: [Filter, string, string][] = [
  ['all', 'All', ''],
  ['needs', 'Needs you', 'Nothing needs you right now.'],
  ['starred', 'Starred', 'Nothing in your inbox has a star. Press S to add one.'],
  ['later', 'Later', 'Nothing is put off. Press H on a mail to have it come back another day.'],
];

type Props = RowActions & {
  rows: Row[] | null;
  filter: Filter;
  onFilter(to: Filter): void;
  /** Whether Ada sorts, so that there is something to filter by. */
  sorts: boolean;
  labels: Label[];
  /** True until Gmail has answered once, so an empty list is not mistaken for a clear inbox. */
  waiting: boolean;
  /** Set while Gmail has older mail than the list shows. */
  older: Older | null;
  heldUp: boolean;
  selected: number;
  /** Goes up each time the person moves the highlight, which brings it into view. */
  moved: number;
  /** Goes up each time the person takes mail off the list. */
  cleared: number;
  recap: string;
  onOlder(): void;
};

export function Inbox({ rows, filter, onFilter, sorts, labels, waiting, older, heldUp, selected, moved, cleared, recap, onOlder, ...actions }: Props) {
  if (!rows) return null;
  const all = filter === 'all';
  const over = all && !rows.length && !older && !waiting;
  return (
    <div className="wide steady">
      <header className="title">
        <h1>Inbox</h1>
        {FILTERS.filter(([f]) => f !== 'needs' || sorts).map(([f, name]) => (
          <button key={f} className="r filter" aria-pressed={f === filter} onClick={() => onFilter(f)}>{name}</button>
        ))}
      </header>
      {over && <Done title="Your inbox is clear" text={recap || 'Nothing is waiting for you.'} />}
      {!rows.length && !over && (!all || !older) && <p className="empty">{all ? 'Getting your newest conversations.' : FILTERS.find(([f]) => f === filter)![2]}</p>}
      <Lines key={filter} rows={rows} labels={labels} selected={selected} moved={moved} cleared={cleared} actions={actions} />
      {older && all && <End state={older} heldUp={heldUp} length={rows.length} onOlder={onOlder} />}
    </div>
  );
}

const NO_TAGS: string[] = [];

type LinesProps = { rows: Row[]; labels: Label[]; selected: number; moved: number; cleared: number; actions: RowActions };

function Lines({ rows, labels, selected, moved, cleared, actions }: LinesProps) {
  const list = useRef<HTMLDivElement>(null);
  const latest = useRef(actions);
  latest.current = actions;
  useSteadyLines(list, selected, cleared, (i) => rows[i] && actions.onSelect(rows[i]));
  useEffect(() => {
    if (moved) list.current?.children[selected]?.scrollIntoView({ block: 'nearest' });
    // Mail that arrives also changes `selected`, and must not scroll.
  }, [moved]);
  return (
    <div ref={list}>
      {rows.map((row, i) => (
        <Line key={row.id} row={row} on={i === selected} latest={latest} tags={row.labels.length ? labels.filter((l) => row.labels.includes(l.id)).map((l) => l.name) : NO_TAGS} />
      ))}
    </div>
  );
}

/**
 * Keeps what you are reading in place when something changes above it. At the top of the list, new mail shows at once
 * instead. The Mac window cannot do this by itself, so the browser's own way is off for the inbox in both.
 */
function useSteadyLines(list: RefObject<HTMLDivElement | null>, selected: number, cleared: number, onSelect: (i: number) => void) {
  const before = useRef<{ lines: { line: HTMLElement; top: number }[]; cleared: number }>({ lines: [], cleared });
  const scroll = useRef(0);
  useEffect(() => {
    const note = (e: Event) => {
      if (e.target instanceof HTMLElement && e.target === list.current?.closest('main')) scroll.current = e.target.scrollTop;
    };
    window.addEventListener('scroll', note, { capture: true, passive: true });
    return () => window.removeEventListener('scroll', note, { capture: true });
  }, [list]);

  useLayoutEffect(() => {
    const view = list.current?.closest('main');
    if (!list.current || !view) return;
    const lines = Array.from(list.current.children as HTMLCollectionOf<HTMLElement>, (line) => ({ line, top: line.offsetTop }));
    const old = before.current;
    before.current = { lines, cleared };
    // After your own archive the next line closes the gap, right under the pointer.
    if (!old.lines.length || old.cleared !== cleared) return;

    const height = view.clientHeight;
    let start = view.scrollTop;
    // A list that got shorter has already pulled its end up.
    if (start < scroll.current && start + height >= view.scrollHeight - 1) start = scroll.current;
    const on = lines[selected];
    const was = old.lines.find((o) => o.line === on?.line);

    const inView = (top: number) => top >= start && top < start + height;
    if (start <= old.lines[0].top) {
      // One or two new mails leave the highlight on its conversation. When a whole screen comes in, it starts over.
      if (was && inView(was.top) && !inView(on.top) && on.top - was.top > height / 2) onSelect(0);
      return;
    }
    // A line with a new reply moves by itself, so what most lines in view did counts.
    const moves = new Map<number, number>();
    for (const { line, top } of old.lines) {
      if (inView(top) && line.isConnected) moves.set(line.offsetTop - top, (moves.get(line.offsetTop - top) ?? 0) + 1);
    }
    const [by] = [...moves].reduce((most, m) => (m[1] > most[1] ? m : most), [0, 0]);
    if (view.scrollTop !== start + by) view.scrollTop = start + by;
    scroll.current = view.scrollTop;
    if (was && inView(was.top) && !inView(on.top - by)) {
      // The highlighted line left on its own. The one that took its place is what you are looking at.
      const next = lines.findIndex((l) => l.top - by >= was.top);
      onSelect(next < 0 ? lines.length - 1 : next);
    }
  });
}

/** What shows at the end of a line while it is highlighted. */
export function Acts({ row, latest }: { row: Row; latest: { current: RowActions } }) {
  return (
    <span className="acts">
      <button tabIndex={-1} onClick={() => latest.current.onLater(row)}>Later <span className="key">H</span></button>
      <button tabIndex={-1} onClick={() => latest.current.onArchive(row)}>Archive <span className="key">E</span></button>
    </span>
  );
}

type LineProps = { row: Row; on: boolean; latest: { current: RowActions }; tags: string[] };

/** Kept apart so that moving through a long list only redraws the two lines that change. */
export const Line = memo(
  function Line({ row, on, latest, tags }: LineProps) {
    return (
      <div
        className="row"
        data-row={row.id}
        data-on={on}
        // Only a real move selects, so rows sliding under a still pointer do not steal the selection.
        onMouseMove={(e) => (e.movementX || e.movementY) && !on && latest.current.onSelect(row)}
      >
        <button className="r" onClick={() => latest.current.onOpen(row)} onFocus={() => latest.current.onSelect(row)} data-unread={row.unread}>
          <span className="cut sender">
            {row.sender}
            {row.count > 1 && <span className="count"> {row.count}</span>}
          </span>
          <span className="cut what"><span className="subject">{row.subject}</span><span className="snippet">{row.snippet}</span></span>
          {[...(row.later ? [backOn(row.later)] : row.back ? ['Back from Later'] : []), ...(row.starred ? ['Starred'] : []), ...tags].slice(0, 3).map((t) => <span key={t} className="cut tag">{t}</span>)}
          <span className="when">{shortDate(row.date)}</span>
          {row.unread && <span className="hidden">Unread</span>}
        </button>
        <Acts row={row} latest={latest} />
      </div>
    );
  },
  // Every load makes new row objects, so compare what they say.
  (a, b) => a.on === b.on && JSON.stringify([a.row, a.tags]) === JSON.stringify([b.row, b.tags]),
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
