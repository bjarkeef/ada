import { useEffect, useMemo, useRef, useState } from 'react';
import { failure, type Backend, type Row } from './backend';
import { shortDate } from './dates';

export type Action = { name: string; key?: string; run(): void };
export type Search = ReturnType<typeof useSearch>;

const STEP = 15;
export const SEARCH_KEY = /mac/i.test(navigator.platform) ? '⌘K' : 'Ctrl K';

/** Newest first, each conversation once. */
export function merge(...lists: Row[][]): Row[] {
  return [...new Map(lists.flat().map((r) => [r.id, r])).values()].sort((a, b) => b.date - a.date);
}

/** While `busy`, asks now and then whether Google's limit is what it waits for. */
export function useHeldUp(backend: Backend, busy: boolean): boolean {
  const [held, setHeld] = useState(false);
  useEffect(() => {
    if (!busy) return;
    const timer = setInterval(() => void backend.heldUp().then(setHeld, () => {}), 1000);
    return () => {
      clearInterval(timer);
      setHeld(false);
    };
  }, [backend, busy]);
  return held;
}

/** Shows matches from this computer at once and adds the ones from the whole mailbox when Gmail answers. */
export function useSearch(backend: Backend) {
  const [typed, setTyped] = useState('');
  const [count, setCount] = useState(STEP);
  const [again, setAgain] = useState(0);
  const [picked, setPicked] = useState('');
  const [saved, setSaved] = useState<Row[]>([]);
  const [found, setFound] = useState<Row[]>([]);
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const words = typed.trim();
  const heldUp = useHeldUp(backend, busy);

  useEffect(() => {
    let live = true;
    setProblem('');
    setBusy(false);
    if (!words) {
      setSaved([]);
      return;
    }
    backend.searchSaved(words).then((r) => live && setSaved(r), (e) => live && setProblem(failure(e).message));
    if (words.length < 2) return () => void (live = false);
    setBusy(true);
    // Waits for a pause in the typing, because Google limits how much can be asked per minute.
    const wait = setTimeout(async () => {
      try {
        const r = await backend.search(words, count);
        if (!live) return;
        setFound(r.rows);
        setMore(r.more);
      } catch (e) {
        const f = failure(e);
        if (live && f.kind !== 'cancelled') setProblem(f.kind === 'offline' ? 'You are offline, so this is only mail saved on this computer.' : f.message);
      }
      if (live) setBusy(false);
    }, count > STEP ? 0 : 500);
    return () => {
      live = false;
      clearTimeout(wait);
    };
  }, [backend, words, count, again]);

  return {
    typed,
    rows: useMemo(() => merge(saved, found), [saved, found]),
    more,
    busy,
    heldUp,
    problem,
    /** The highlighted line, kept so that coming back from a conversation continues where you were. */
    picked,
    pick: setPicked,
    type(text: string) {
      setTyped(text);
      setPicked('');
      if (text.trim() === words) return;
      setFound([]);
      setMore(false);
      setCount(STEP);
    },
    older: () => setCount(count + STEP),
    refresh() {
      setAgain((n) => n + 1);
      if (picked.startsWith('do ')) setPicked('');
    },
    change(id: string, to: Partial<Row>) {
      const apply = (rows: Row[]) => rows.map((r) => (r.id === id ? { ...r, ...to } : r));
      setSaved(apply);
      setFound(apply);
    },
  };
}

type Item = { id: string; run(): void } & ({ row: Row } | { action: Action } | { older: true });

export function SearchBox({ search, actions, onOpen, onClose }: { search: Search; actions: Action[]; onOpen(row: Row): void; onClose(): void }) {
  const box = useRef<HTMLDialogElement>(null);
  const { picked, pick } = search;
  const words = search.typed.trim();
  // Actions come first, so late answers from Gmail never push them around. Only the start of a name counts, so that
  // Enter after looking for a mail never does something else.
  const doing = actions.filter((a) => a.name.toLowerCase().startsWith(words.toLowerCase()));
  const items: Item[] = [
    ...doing.map((action) => ({ id: `do ${action.name}`, action, run: action.run })),
    ...(words ? search.rows.map((row) => ({ id: row.id, row, run: () => onOpen(row) })) : []),
    ...(words && search.more ? [{ id: 'older', older: true as const, run: search.older }] : []),
  ];
  // When the picked line is gone, nothing is picked, so Enter cannot land on another action.
  const at = picked ? items.findIndex((i) => i.id === picked) : 0;
  const firstMail = doing.length;

  useEffect(() => {
    box.current?.showModal();
  }, []);
  useEffect(() => {
    box.current?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' });
  }, [picked, search.typed]);

  const choose = (item: Item | undefined) => {
    if (!item) return;
    if (!('older' in item)) onClose();
    else if (search.busy) return;
    // The first new result takes the place of this line.
    else pick(items[at - 1]?.id ?? '');
    item.run();
  };
  const move = (by: number) => {
    const next = items[Math.max(0, Math.min(items.length - 1, at + by))];
    if (next) pick(next.id);
  };

  const state = search.problem || (!words ? '' : search.busy ? (search.heldUp ? 'Google limits how much Ada can fetch per minute. The rest comes by itself.' : 'Searching all your mail') : words.length > 1 && !search.rows.length ? 'No mail found' : '');
  return (
    <dialog
      ref={box}
      className="search"
      aria-label="Search"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onMouseDown={(e) => e.target === box.current && onClose()}
    >
      <div>
        <input
          autoFocus
          role="combobox"
          aria-label="Search mail or find an action"
          aria-expanded="true"
          aria-controls="results"
          aria-activedescendant={items[at] ? `result-${at}` : undefined}
          placeholder="Search mail or find an action"
          value={search.typed}
          spellCheck={false}
          autoComplete="off"
          onFocus={(e) => e.target.select()}
          onChange={(e) => search.type(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            // Asking for the box again starts a new search.
            if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') return void e.currentTarget.select();
            if (e.key === 'ArrowDown') move(1);
            else if (e.key === 'ArrowUp') move(-1);
            else if (e.key === 'Enter') choose(items[at]);
            else if (e.key !== 'Tab') return;
            e.preventDefault();
          }}
        />
        <div id="results" role="listbox" aria-label="Results">
          {items.map((item, i) => (
            <div key={item.id} role="presentation">
              {i === 0 && doing.length > 0 && <p className="part">Actions</p>}
              {i === firstMail && 'row' in item && <p className="part">Mail</p>}
              <div
                id={`result-${i}`}
                role="option"
                aria-selected={i === at}
                className="result"
                onMouseMove={(e) => (e.movementX || e.movementY) && i !== at && pick(item.id)}
                onClick={() => choose(item)}
              >
                {'action' in item && <><span>{item.action.name}</span><span className="key">{item.action.key}</span></>}
                {'older' in item && <span>{search.busy ? 'Getting older results' : 'Show older results'}</span>}
                {'row' in item && (
                  <>
                    <span className="cut from" data-unread={item.row.unread}>{item.row.sender}</span>
                    <span className="cut what"><span className="subject">{item.row.subject}</span><span className="snippet">{item.row.snippet}</span></span>
                    <span className="time">{shortDate(item.row.date)}</span>
                  </>
                )}
              </div>
            </div>
          ))}
        </div>
        <p className="note" role="status">{state || (words ? '' : 'You can also search the way Gmail does, such as from:sofie or has:attachment.')}</p>
      </div>
    </dialog>
  );
}
