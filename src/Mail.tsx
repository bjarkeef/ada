import { useCallback, useEffect, useRef, useState } from 'react';
import { AdaFace } from './Ada';
import { failure, type Backend, type Conversation as Thread, type Failure, type Row, type Rows } from './backend';
import { Conversation } from './Conversation';
import { clock } from './dates';
import type { OnFile } from './Files';
import { Inbox, type Older } from './Inbox';
import { SEARCH_KEY, SearchBox, useHeldUp, useSearch, type Action } from './Search';
import { Settings } from './Settings';
import type { Theme } from './theme';
import { UpdateButton, type Update } from './update';

/** `trail` holds the search results a conversation was opened from, which J and K then go through. */
type Screen = { at: 'inbox' } | { at: 'thread'; thread: Thread; row: Row; trail: Row[] | null; problem?: string } | { at: 'settings' };
type Toast = { text: string; undo?: string; show?: () => void };

const EVERY = 60_000;

export function Mail({ backend, email, theme, update, onLeave }: { backend: Backend; email: string; theme: Theme; update: Update; onLeave?: () => void }) {
  const [rows, setRows] = useState<Row[] | null>(null);
  const [more, setMore] = useState(false);
  const [older, setOlder] = useState<Older>('ready');
  const [searching, setSearching] = useState(false);
  const search = useSearch(backend);
  const [screen, setScreen] = useState<Screen>({ at: 'inbox' });
  const heldUp = useHeldUp(backend, older === 'busy' || (screen.at === 'thread' && !screen.thread.whole && !screen.problem));
  /** The highlighted conversation. Kept by id, because mail that arrives moves the lines. */
  const [selected, setSelected] = useState('');
  const place = useRef(0);
  const [moved, setMoved] = useState(0);
  const moveTo = (id: string) => {
    setSelected(id);
    setMoved((n) => n + 1);
  };
  const [toast, setToast] = useState<Toast | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [synced, setSynced] = useState<number | null>(null);
  const [problem, setProblem] = useState<Failure | null>(null);
  const [cleared, setCleared] = useState(0);
  const busy = useRef(false);

  const show = useCallback((inbox: Rows) => {
    setRows(inbox.rows);
    setMore(inbox.more);
  }, []);

  // News can come many times a second while mail is fetched. Asking again only after the last answer keeps up with it.
  const loading = useRef<'no' | 'yes' | 'again'>('no');
  const load = useCallback(async () => {
    if (loading.current !== 'no') {
      loading.current = 'again';
      return;
    }
    do {
      loading.current = 'yes';
      try {
        show(await backend.inbox());
      } catch (e) {
        setProblem(failure(e));
      }
    } while ((loading.current as string) === 'again');
    loading.current = 'no';
  }, [backend, show]);

  const sync = useCallback(async () => {
    if (busy.current) return;
    busy.current = true;
    setSyncing(true);
    try {
      await backend.sync();
      setProblem(null);
      setSynced(Date.now());
      setOlder((o) => (o === 'failed' ? 'ready' : o));
    } catch (e) {
      setProblem(failure(e));
    } finally {
      busy.current = false;
      setSyncing(false);
      await load();
    }
  }, [backend, load]);

  useEffect(() => {
    void load();
    void sync();
    const stop = backend.onChange(() => void load());
    const timer = setInterval(() => void sync(), EVERY);
    const focus = () => void sync();
    window.addEventListener('focus', focus);
    return () => {
      stop();
      clearInterval(timer);
      window.removeEventListener('focus', focus);
    };
  }, [backend, load, sync]);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 8000);
    return () => clearTimeout(t);
  }, [toast]);

  const list = rows ?? [];
  const at = list.findIndex((r) => r.id === selected);
  // When it is gone, the line that took its place is next.
  const current = at >= 0 ? at : Math.min(place.current, Math.max(0, list.length - 1));
  const currentId = list[current]?.id;
  useEffect(() => {
    place.current = current;
    // Until the first answer from Gmail the highlight waits at the top for the newest mail.
    if (synced && at < 0 && currentId) setSelected(currentId);
  }, [at, current, currentId, synced]);

  const getOlder = async () => {
    if (older === 'busy') return;
    setOlder('busy');
    try {
      await backend.older();
      await load();
      setOlder('ready');
    } catch {
      setOlder('failed');
    }
  };

  // Fetching a conversation can take a while. The answer only counts if nothing else was opened since.
  const visit = useRef(0);
  const go = (to: Screen) => {
    visit.current++;
    setScreen(to);
  };

  /** Shows what is on this computer at once and the full text when it comes. `otherwise` runs when there is nothing to show. */
  const open = async (row: Row | undefined, trail: Row[] | null = null, otherwise?: (problem: string) => void) => {
    if (!row) return;
    const mine = ++visit.current;
    let shown = false;
    const show = (thread: Thread, problem?: string) => {
      // The row and the trail may have changed since, by an undo.
      const again = shown;
      setScreen((s) => (again && s.at === 'thread' ? { ...s, thread, problem } : { at: 'thread', thread, row, trail, problem }));
      shown = true;
      if (!thread.whole || !thread.unread) return;
      setRows((now) => now?.map((r) => (r.id === row.id ? { ...r, unread: false } : r)) ?? now);
      search.change(row.id, { unread: false });
      void backend.markRead(row.id).catch((e) => setProblem(failure(e)));
    };
    let thread: Thread | null = null;
    let complete = false;
    let problem = 'This conversation is no longer in your mail.';
    try {
      thread = await backend.conversation(row.id);
      if (mine !== visit.current) return;
      if (thread) {
        if (list.some((r) => r.id === row.id)) setSelected(row.id);
        if (trail) search.pick(row.id);
        show(thread);
      }
      complete = !!thread?.whole;
      if (!complete) thread = await backend.wholeConversation(row.id);
    } catch (e) {
      const f = failure(e);
      problem = f.kind === 'offline' ? 'The full text is not on this computer yet. It comes when you are online.' : f.message;
    }
    if (mine !== visit.current) return;
    if (thread) {
      if (!complete) show(thread, thread.whole ? undefined : problem);
    } else {
      if (shown) go({ at: 'inbox' });
      if (otherwise) otherwise(problem);
      else {
        setToast({ text: problem });
        if (shown && trail) openSearch();
      }
      void load();
    }
  };

  const openSearch = () => {
    search.refresh();
    setSearching(true);
  };
  const notFound = (problem: string) => {
    setToast({ text: problem });
    openSearch();
  };
  const back = () => {
    go({ at: 'inbox' });
    if (screen.at === 'thread' && screen.trail) openSearch();
  };

  /** Notes in the search results and the open conversation whether something is in the inbox. */
  const placeInInbox = (id: string, inInbox: boolean) => {
    const apply = (r: Row) => (r.id === id ? { ...r, inInbox } : r);
    search.change(id, { inInbox });
    setScreen((s) => (s.at === 'thread' ? { ...s, row: apply(s.row), trail: s.trail && s.trail.map(apply) } : s));
    return apply;
  };

  /** `select` leaves the list where it is when the pointer does the archiving. */
  const archive = async (id: string, select = moveTo) => {
    const at = list.findIndex((r) => r.id === id);
    const rest = list.filter((r) => r.id !== id);
    if (at >= 0) {
      setRows(rest);
      select(rest[Math.min(at, rest.length - 1)]?.id ?? '');
      setCleared((n) => n + 1);
    }
    const apply = placeInInbox(id, false);
    setToast({ text: 'Archived.', undo: id });
    if (screen.at === 'thread') {
      const trail = screen.trail && screen.trail.map(apply);
      const next = trail ? trail[trail.findIndex((r) => r.id === id) + 1] : rest[Math.min(Math.max(0, at), rest.length - 1)];
      if (next) void open(next, trail, back);
      else back();
    }
    try {
      await backend.setArchived(id, true);
    } catch (e) {
      setProblem(failure(e));
      setToast({ text: 'That could not be archived.' });
      placeInInbox(id, true);
      void load();
    }
  };

  const undo = async () => {
    const id = toast?.undo;
    if (!id) return;
    setToast(null);
    try {
      await backend.setArchived(id, false);
      placeInInbox(id, true);
      const now = await backend.inbox();
      show(now);
      const at = now.rows.findIndex((r) => r.id === id);
      if (at >= 0) {
        moveTo(id);
        setCleared((n) => Math.max(0, n - 1));
      }
    } catch (e) {
      setProblem(failure(e));
    }
    if (screen.at !== 'thread' || !screen.trail) go({ at: 'inbox' });
  };

  const onFile: OnFile = async (message, file, opening) => {
    const { part } = file;
    if (part === null) return;
    try {
      const name = await backend.saveFile(message, part, opening);
      const show = () => void backend.showFile(message, part).catch((e) => setToast({ text: failure(e).message }));
      setToast({ text: `${name} is in Downloads.`, show });
    } catch (e) {
      const f = failure(e);
      setToast({ text: f.kind === 'offline' ? 'Files can only be fetched while you are online.' : f.message });
    }
  };

  const step = (by: number) => {
    // From a search, J and K go through its results.
    const through = (screen.at === 'thread' && screen.trail) || list;
    if (!through.length) return;
    const from = screen.at === 'thread' ? through.findIndex((r) => r.id === screen.thread.id) : current;
    // A conversation that is no longer in the inbox has no place in the list, so J continues from the selection.
    const to = Math.max(0, Math.min(through.length - 1, from < 0 ? current : from + by));
    if (screen.at === 'thread') {
      if (to !== from) void open(through[to], screen.trail);
    } else moveTo(through[to].id);
  };

  const canArchive = screen.at === 'thread' ? screen.row.inInbox || list.some((r) => r.id === screen.thread.id) : screen.at === 'inbox' && !!list[current];
  const archiveThis = () => {
    if (canArchive) void archive(screen.at === 'thread' ? screen.thread.id : list[current].id);
  };
  const actions: Action[] = [
    ...(canArchive ? [{ name: screen.at === 'thread' ? 'Archive this conversation' : 'Archive the selected conversation', key: 'E', run: archiveThis }] : []),
    ...(toast?.undo ? [{ name: 'Undo the last archive', key: 'Z', run: () => void undo() }] : []),
    ...(screen.at !== 'inbox' ? [{ name: 'Inbox', key: 'I', run: () => go({ at: 'inbox' }) }] : []),
    ...(screen.at !== 'settings' ? [{ name: 'Settings', run: () => go({ at: 'settings' }) }] : []),
    ...(backend.sample ? [] : [{ name: 'Check for new mail', run: () => void sync() }]),
    ...(update.ready && !update.busy ? [{ name: 'Restart to update', run: update.install }] : []),
  ];

  const keys = (e: KeyboardEvent) => {
    if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      if (!searching) openSearch();
      return;
    }
    if (searching) return;
    const el = e.target instanceof HTMLElement ? e.target : null;
    if (e.ctrlKey || e.metaKey || e.altKey || el?.closest('input, textarea, select')) return;
    const run: Record<string, (() => void) | undefined> = {
      z: () => void undo(),
      i: () => go({ at: 'inbox' }),
      Escape: back,
      '/': openSearch,
      ...(screen.at === 'settings'
        ? {}
        : {
            j: () => step(1),
            k: () => step(-1),
            ArrowDown: screen.at === 'inbox' ? () => step(1) : undefined,
            ArrowUp: screen.at === 'inbox' ? () => step(-1) : undefined,
            e: () => {
              if (!e.repeat) archiveThis();
            },
            // A focused button handles Enter by itself.
            Enter: screen.at === 'inbox' && !el?.closest('button') ? () => void open(list[current]) : undefined,
          }),
    };
    const action = run[e.key.length === 1 ? e.key.toLowerCase() : e.key];
    if (!action) return;
    e.preventDefault();
    action();
  };
  const latest = useRef(keys);
  latest.current = keys;
  const [onKey] = useState(() => (e: KeyboardEvent) => latest.current(e));
  useEffect(() => {
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onKey]);

  const signInAgain = async () => {
    try {
      await backend.signIn(null);
      setProblem(null);
      void sync();
    } catch (e) {
      setProblem(failure(e));
    }
  };

  const unread = list.filter((r) => r.unread).length;
  const state = backend.sample
    ? 'Nothing here is real or sent.'
    : problem?.kind === 'offline'
      ? 'Offline. Showing saved mail.'
      : syncing && !synced
        ? 'Getting your mail'
        : synced
          ? `Updated ${clock(synced)}`
          : '';

  return (
    <div className="shell">
      <nav aria-label="Main">
        <span className="brand"><AdaFace size={26} mood={syncing && !synced && !backend.sample ? 'thinking' : 'calm'} />Ada</span>
        <button className="r" aria-current={screen.at !== 'settings'} onClick={() => go({ at: 'inbox' })}>
          Inbox<span className="count">{unread || ''}</span>
        </button>
        <button className="r" aria-haspopup="dialog" onClick={openSearch}>Search<span className="key">{SEARCH_KEY}</span></button>
        <span className="state" role="status">{state}</span>
        <UpdateButton update={update} className="r" />
        <button className="r" aria-current={screen.at === 'settings'} onClick={() => go({ at: 'settings' })}>Settings</button>
      </nav>
      <main>
        {problem && problem.kind !== 'offline' && problem.kind !== 'cancelled' && (
          <div className="card notice" role="alert">
            <span>{problem.message}</span>
            {problem.kind === 'signed-out' || !synced ? (
              <button className="quiet" onClick={() => void (problem.kind === 'signed-out' ? signInAgain() : sync())}>
                {problem.kind === 'signed-out' ? 'Sign in' : 'Try again'}
              </button>
            ) : null}
          </div>
        )}
        {update.failed && update.ready && screen.at !== 'settings' && (
          <div className="card notice" role="alert">{update.note}</div>
        )}
        {screen.at === 'inbox' && (
          <Inbox
            rows={rows}
            waiting={!synced && !problem}
            older={more ? older : null}
            heldUp={heldUp}
            selected={current}
            moved={moved}
            cleared={cleared}
            onSelect={(i) => setSelected(list[i].id)}
            onOpen={(r) => void open(r)}
            onArchive={(r) => void archive(r.id, setSelected)}
            onOlder={() => void getOlder()}
          />
        )}
        {screen.at === 'thread' && (
          <Conversation
            key={screen.thread.id}
            thread={screen.thread}
            dark={theme.dark}
            heldUp={heldUp}
            problem={screen.problem}
            onRetry={() => void open(screen.row, screen.trail)}
            back={screen.trail ? 'Search' : 'Inbox'}
            onBack={back}
            onNext={() => step(1)}
            onArchive={canArchive ? archiveThis : undefined}
            onFile={onFile}
            onPictures={backend.pictures}
            onKey={onKey}
          />
        )}
        {screen.at === 'settings' && <Settings backend={backend} email={email} theme={theme} update={update} onLeave={onLeave} />}
      </main>
      {searching && (
        <SearchBox search={search} actions={actions} onOpen={(r) => void open(r, search.rows, notFound)} onClose={() => setSearching(false)} />
      )}
      {toast && (
        <div className="toast" role="status">
          {toast.text}
          {toast.undo && <button onClick={() => void undo()}>Undo <span className="key">Z</span></button>}
          {toast.show && <button onClick={toast.show}>Show in folder</button>}
        </div>
      )}
    </div>
  );
}
