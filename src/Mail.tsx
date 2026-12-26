import { useCallback, useEffect, useRef, useState } from 'react';
import { AdaFace } from './Ada';
import { failure, type AdaState, type Backend, type Conversation as Thread, type Failure, type Label, type Row } from './backend';
import { Conversation } from './Conversation';
import { clock } from './dates';
import type { OnFile } from './Files';
import { Inbox, type Filter, type Older } from './Inbox';
import { dayName } from './later';
import { LabelMenu, LaterMenu, type Anchor } from './Menu';
import { SEARCH_KEY, SearchBox, useHeldUp, useSearch, type Action } from './Search';
import { Settings } from './Settings';
import { groups, needsYou } from './sorting';
import type { Theme } from './theme';
import { Today } from './Today';
import { UpdateButton, type Update } from './update';

/** Today is only there while Ada sorts. Without it, the inbox takes its place. */
type List = 'today' | 'inbox';
/** `from` is the list Back leads to. `trail` holds the search results a conversation was opened from, which J and K then go through. */
type Screen = { at: List } | { at: 'thread'; thread: Thread; row: Row; from: List; trail: Row[] | null; problem?: string } | { at: 'settings' };
/** What can be done to mail that takes it out of a list, or brings it back. */
type Take = { to: 'archive' } | { to: 'later'; until: number } | { to: 'inbox' };
/** How the rows were before, and what was done to them. */
type Undo = { rows: Row[]; take: Take; from: List };
type Toast = { text: string; undo?: Undo; show?: () => void };

const EVERY = 60_000;

export function Mail({ backend, email, theme, update, onLeave }: { backend: Backend; email: string; theme: Theme; update: Update; onLeave?: () => void }) {
  const [rows, setRows] = useState<Row[] | null>(null);
  const [putOff, setPutOff] = useState<Row[]>([]);
  const [labels, setLabels] = useState<Label[]>([]);
  const [ada, setAda] = useState<AdaState | null>(null);
  const [more, setMore] = useState(false);
  const [older, setOlder] = useState<Older>('ready');
  const [searching, setSearching] = useState(false);
  const search = useSearch(backend);
  const [screen, setScreen] = useState<Screen>({ at: 'today' });
  const [filter, setFilter] = useState<Filter>('all');
  /** The group in Today whose mails show. */
  const [group, setGroup] = useState('');
  const [menu, setMenu] = useState<{ kind: 'later' | 'labels'; id: string; anchor: Anchor } | null>(null);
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
  /** Goes up each time mail is taken off a list by hand. */
  const [cleared, setCleared] = useState(0);
  /** What left the inbox by hand since the window opened. */
  const [done, setDone] = useState({ archive: 0, later: 0 });
  const busy = useRef(false);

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
        const [inbox, later, names, state] = await Promise.all([backend.inbox(), backend.putOff(), backend.labels(), backend.adaState()]);
        setRows(inbox.rows);
        setMore(inbox.more);
        setPutOff(later);
        setLabels(names);
        setAda(state);
      } catch (e) {
        setProblem(failure(e));
      }
    } while ((loading.current as string) === 'again');
    loading.current = 'no';
  }, [backend]);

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

  const sorts = !!ada?.sorts;
  const inbox = rows ?? [];
  const needs = sorts ? inbox.filter(needsYou) : [];
  const rest = groups(inbox);
  const home = (to: List): List => (sorts ? to : 'inbox');
  const origin: List = home(screen.at === 'thread' ? screen.from : screen.at === 'settings' ? 'today' : screen.at);
  /** What J and K go through. */
  const list =
    origin === 'today' ? [...needs, ...(rest.find((g) => g.kind === group)?.rows ?? [])]
      : filter === 'needs' && sorts ? needs
        : filter === 'starred' ? inbox.filter((r) => r.starred)
          : filter === 'later' ? putOff
            : inbox;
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
  const startAtTop = () => {
    setSelected('');
    place.current = 0;
  };
  const goTo = (to: List) => {
    if (home(to) !== origin) startAtTop();
    go({ at: to });
  };

  /** Shows what is on this computer at once and the full text when it comes. `otherwise` runs when there is nothing to show. */
  const open = async (row: Row | undefined, trail: Row[] | null = null, otherwise?: (problem: string) => void) => {
    if (!row) return;
    const mine = ++visit.current;
    let shown = false;
    const show = (thread: Thread, problem?: string) => {
      // The row and the trail may have changed since, by an undo.
      const again = shown;
      setScreen((s) => (again && s.at === 'thread' ? { ...s, thread, problem } : { at: 'thread', thread, row, from: origin, trail, problem }));
      shown = true;
      if (!thread.whole || !thread.unread) return;
      patch(row.id, { unread: false });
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
      if (shown) go({ at: origin });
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
    go({ at: origin });
    if (screen.at === 'thread' && screen.trail) openSearch();
  };

  /** Notes a change everywhere a conversation shows. */
  const patch = (id: string, to: Partial<Row>) => {
    const apply = (r: Row) => (r.id === id ? { ...r, ...to } : r);
    setRows((now) => now && now.map(apply));
    setPutOff((now) => now.map(apply));
    search.change(id, to);
    setScreen((s) => (s.at === 'thread' ? { ...s, row: apply(s.row), trail: s.trail && s.trail.map(apply) } : s));
  };

  /** Shows a change at once and takes it back if it cannot be saved. */
  const change = async (row: Row, to: Partial<Row>, save: () => Promise<void>) => {
    patch(row.id, to);
    try {
      await save();
    } catch (e) {
      setToast({ text: failure(e).message });
      patch(row.id, row);
      void load();
    }
  };

  const count = (rows: Row[], take: Take, by: 1 | -1) => {
    if (take.to === 'inbox') return;
    const n = rows.filter((r) => r.inInbox).length * by;
    setDone((d) => ({ ...d, [take.to]: Math.max(0, d[take.to] + n) }));
  };

  /**
   * Archives mail, puts it off or brings it back, and moves on to the next one. `select` leaves the list where it is
   * when the pointer did it.
   */
  const takeAway = async (taken: Row[], take: Take, select = moveTo) => {
    const until = take.to === 'later' ? take.until : null;
    const now = Date.now();
    const to: Partial<Row> = { inInbox: take.to === 'inbox', later: until, ...(take.to === 'inbox' ? { back: now } : {}) };
    const ids = new Set(taken.map((r) => r.id));
    const stays = (r: Row) => !ids.has(r.id);
    const changed = taken.map((r) => ({ ...r, ...to }));
    taken.forEach((r) => patch(r.id, to));
    setRows((all) => all && [...(take.to === 'inbox' ? changed : []), ...all.filter(stays)]);
    setPutOff((all) => [...all.filter(stays), ...(until ? changed : [])].sort((a, b) => a.later! - b.later!));
    count(taken, take, 1);
    setToast({
      text: until ? `Comes back ${dayName(until)}.` : take.to === 'inbox' ? 'Back in your inbox.' : taken.length > 1 ? `${taken.length} archived.` : 'Archived.',
      undo: { rows: taken, take, from: origin },
    });

    // Putting it off to another day keeps it in the list of what is put off.
    const same = !!until && list === putOff;
    const at = list.findIndex((r) => ids.has(r.id));
    const left = same ? list : list.filter(stays);
    const next = left[Math.min(Math.max(0, at), left.length - 1)];
    if (at >= 0) select(next?.id ?? '');
    setCleared((n) => n + 1);
    // Nothing needs you any more, so show that instead of going on to the rest.
    const over = needs.length > 0 && !needs.some(stays) && (origin === 'today' || filter === 'needs');
    if (screen.at === 'thread' && !same) {
      const trail = screen.trail && screen.trail.map((r) => (stays(r) ? r : { ...r, ...to }));
      const then = trail ? trail[trail.findIndex((r) => ids.has(r.id)) + 1] : over ? undefined : next;
      if (then) void open(then, trail, back);
      else if (over && !trail) goTo('today');
      else back();
    } else if (over && screen.at !== 'settings') goTo('today');

    try {
      for (const { id } of taken) {
        if (take.to === 'archive') await backend.setArchived(id, true);
        else if (take.to === 'later') await backend.setLater(id, take.until);
        else await backend.bringBack(id, now);
      }
    } catch (e) {
      setProblem(failure(e));
      setToast({ text: 'That could not be saved.' });
      count(taken, take, -1);
      taken.forEach((r) => patch(r.id, r));
      void load();
    }
  };

  const undo = async () => {
    const last = toast?.undo;
    if (!last) return;
    setToast(null);
    try {
      for (const r of last.rows) {
        if (r.later) await backend.setLater(r.id, r.later);
        else if (!r.inInbox) await backend.setArchived(r.id, true);
        else if (last.take.to === 'archive') await backend.setArchived(r.id, false);
        else if (r.back) await backend.bringBack(r.id, r.back);
        else await backend.setLater(r.id, null);
        patch(r.id, r);
      }
      count(last.rows, last.take, -1);
      await load();
      moveTo(last.rows[0].id);
    } catch (e) {
      setProblem(failure(e));
    }
    if (screen.at !== 'thread' || !screen.trail) go({ at: last.from });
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

  /** The conversation that the shortcuts and menus are about. */
  const subject = screen.at === 'thread' ? screen.row : screen.at === 'settings' ? undefined : list[current];
  const canArchive = !!subject && (subject.inInbox || !!subject.later);
  const archiveThis = () => {
    if (canArchive) void takeAway([subject], { to: 'archive' });
  };
  const star = () => {
    if (subject) void change(subject, { starred: !subject.starred }, () => backend.setStarred(subject.id, !subject.starred));
  };
  const openMenu = (kind: 'later' | 'labels', row = subject) => {
    if (!row) return;
    const at = document.querySelector(screen.at === 'thread' ? `[data-menu=${kind}]` : `[data-row="${CSS.escape(row.id)}"]`)?.getBoundingClientRect();
    setMenu({ kind, id: row.id, anchor: at ? { top: at.top, bottom: at.bottom, right: screen.at === 'thread' ? at.left + 360 : at.right } : null });
  };
  const menuRow = menu && (subject?.id === menu.id ? subject : [...inbox, ...putOff].find((r) => r.id === menu.id));
  const flip = (row: Row, label: string, on: boolean) =>
    change(row, { labels: on ? [...row.labels, label] : row.labels.filter((l) => l !== label) }, () => backend.setLabel(row.id, label, on));
  const makeLabel = async (row: Row, name: string) => {
    try {
      const label = await backend.makeLabel(name);
      setLabels((all) => [...all.filter((l) => l.id !== label.id), label]);
      await flip(row, label.id, true);
    } catch (e) {
      const f = failure(e);
      setToast({ text: f.kind === 'offline' ? 'New labels can only be made while you are online.' : f.message });
    }
  };
  const resort = (row: Row) => {
    const kind = needsYou(row) ? 'other' : 'mine';
    void change(row, { sorted: { kind, line: row.sorted?.line ?? '' } }, () => backend.resort(row.id, kind));
  };

  const which = screen.at === 'thread' ? 'this conversation' : 'the selected conversation';
  const actions: Action[] = [
    ...(canArchive ? [{ name: `Archive ${which}`, key: 'E', run: archiveThis }] : []),
    ...(subject ? [
      { name: `Later for ${which}`, key: 'H', run: () => openMenu('later') },
      { name: subject.starred ? `Remove the star from ${which}` : `Star ${which}`, key: 'S', run: star },
      { name: `Label ${which}`, key: 'L', run: () => openMenu('labels') },
    ] : []),
    ...(sorts && subject?.inInbox ? [{ name: needsYou(subject) ? 'Move out of Needs you' : 'Move to Needs you', run: () => resort(subject) }] : []),
    ...(toast?.undo ? [{ name: 'Undo the last change', key: 'Z', run: () => void undo() }] : []),
    ...(sorts && screen.at !== 'today' ? [{ name: 'Today', key: 'T', run: () => goTo('today') }] : []),
    ...(screen.at === 'thread' || screen.at === 'settings' || origin !== 'inbox' ? [{ name: 'Inbox', key: 'I', run: () => goTo('inbox') }] : []),
    {
      name: 'Show starred mail',
      run: () => {
        search.type('is:starred');
        setSearching(true);
      },
    },
    ...(screen.at !== 'settings' ? [{ name: 'Settings', run: () => go({ at: 'settings' }) }] : []),
    ...(backend.sample ? [] : [{ name: 'Check for new mail', run: () => void sync() }]),
    ...(update.ready && !update.busy ? [{ name: 'Restart to update', run: update.install }] : []),
  ];

  const keys = (e: KeyboardEvent) => {
    if (menu) return;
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
      t: sorts ? () => goTo('today') : undefined,
      i: () => goTo('inbox'),
      Escape: back,
      '/': openSearch,
      ...(screen.at === 'settings'
        ? {}
        : {
            j: () => step(1),
            k: () => step(-1),
            ArrowDown: screen.at !== 'thread' ? () => step(1) : undefined,
            ArrowUp: screen.at !== 'thread' ? () => step(-1) : undefined,
            e: () => {
              if (!e.repeat) archiveThis();
            },
            h: () => openMenu('later'),
            l: () => openMenu('labels'),
            s: () => {
              if (!e.repeat) star();
            },
            // A focused button handles Enter by itself.
            Enter: screen.at !== 'thread' && !el?.closest('button') ? () => void open(list[current]) : undefined,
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

  const unread = inbox.filter((r) => r.unread).length;
  const parts = [done.archive && `${done.archive} archived`, done.later && `${done.later} put off`].filter(Boolean);
  const recap = parts.length ? `${parts.join(' and ')} since you opened Ada.` : '';
  const onList = {
    onSelect: (r: Row) => setSelected(r.id),
    onOpen: (r: Row) => void open(r),
    onArchive: (r: Row) => void takeAway([r], { to: 'archive' }, setSelected),
    onLater: (r: Row) => {
      setSelected(r.id);
      openMenu('later', r);
    },
  };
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
        {sorts && (
          <button className="r" aria-current={screen.at !== 'settings' && origin === 'today'} onClick={() => goTo('today')}>
            Today<span className="count">{needs.length || ''}</span>
          </button>
        )}
        <button className="r" aria-current={screen.at !== 'settings' && origin === 'inbox'} onClick={() => goTo('inbox')}>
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
        {rows && ada && screen.at !== 'thread' && screen.at !== 'settings' && (origin === 'today' ? (
          <Today
            needs={needs}
            groups={rest}
            ada={ada}
            open={group}
            onGroup={setGroup}
            onArchiveAll={(all) => void takeAway(all, { to: 'archive' }, setSelected)}
            selected={current}
            moved={moved}
            ready={!!synced || !!problem}
            recap={recap}
            {...onList}
          />
        ) : (
          <Inbox
            rows={list}
            filter={filter === 'needs' && !sorts ? 'all' : filter}
            onFilter={(to) => {
              startAtTop();
              setFilter(to);
            }}
            sorts={sorts}
            labels={labels}
            waiting={!synced && !problem}
            older={more ? older : null}
            heldUp={heldUp}
            selected={current}
            moved={moved}
            cleared={cleared}
            recap={recap}
            onOlder={() => void getOlder()}
            {...onList}
          />
        ))}
        {screen.at === 'thread' && (
          <Conversation
            key={screen.thread.id}
            thread={screen.thread}
            dark={theme.dark}
            heldUp={heldUp}
            problem={screen.problem}
            onRetry={() => void open(screen.row, screen.trail)}
            back={screen.trail ? 'Search' : origin === 'today' ? 'Today' : 'Inbox'}
            onBack={back}
            onNext={() => step(1)}
            onArchive={canArchive ? archiveThis : undefined}
            onLater={() => openMenu('later')}
            onLabels={() => openMenu('labels')}
            onStar={star}
            starred={screen.row.starred}
            tags={labels.filter((l) => screen.row.labels.includes(l.id)).map((l) => l.name)}
            later={screen.row.later}
            onFile={onFile}
            onPictures={backend.pictures}
            onKey={onKey}
          />
        )}
        {screen.at === 'settings' && <Settings backend={backend} email={email} theme={theme} update={update} ada={ada} onAda={load} onLeave={onLeave} />}
      </main>
      {searching && (
        <SearchBox search={search} actions={actions} onOpen={(r) => void open(r, search.rows, notFound)} onClose={() => setSearching(false)} />
      )}
      {menu?.kind === 'later' && menuRow && (
        <LaterMenu
          sender={menuRow.sender}
          anchor={menu.anchor}
          onPick={(until) => {
            setMenu(null);
            void takeAway([menuRow], { to: 'later', until });
          }}
          onBack={
            menuRow.later
              ? () => {
                  setMenu(null);
                  void takeAway([menuRow], { to: 'inbox' });
                }
              : undefined
          }
          onClose={() => setMenu(null)}
        />
      )}
      {menu?.kind === 'labels' && menuRow && (
        <LabelMenu
          labels={labels}
          on={menuRow.labels}
          anchor={menu.anchor}
          onFlip={(label, on) => void flip(menuRow, label.id, on)}
          onMake={(name) => void makeLabel(menuRow, name)}
          onClose={() => setMenu(null)}
        />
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
