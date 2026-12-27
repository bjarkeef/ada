import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { openUrl } from '@tauri-apps/plugin-opener';

export type Row = {
  id: string;
  sender: string;
  subject: string;
  snippet: string;
  date: number;
  unread: boolean;
  count: number;
  inInbox: boolean;
  starred: boolean;
  /** The ids of its Gmail labels. */
  labels: string[];
  /** When it comes back, while it is put off. */
  later: number | null;
  /** When it came back, if it was put off. */
  back: number | null;
  /** How Ada sorted it. The line can be empty. */
  sorted: { kind: string; line: string } | null;
};

export type Label = { id: string; name: string };

/** How Ada is set up, and what holds it up. */
export type AdaState = {
  sorts: boolean;
  /** Whether a model on your own computers does it, instead of Claude. */
  local: boolean;
  /** The model in Ollama that sorts on this computer. */
  localModel: string | null;
  /** The Claude model. */
  model: string;
  /** Whether this computer has a Claude key. */
  hasKey: boolean;
  unsorted: number;
  notSorted: string | null;
  /** Whether Google Drive may be used to match your computers. */
  matches: boolean;
  notMatched: string | null;
};

/** `more` means Gmail has older ones that are not in the list yet. */
export type Rows = { rows: Row[]; more: boolean };

/** `part` is null when Gmail does not hand it out as a file. `opens` is false for kinds Ada only saves. */
export type Attachment = { name: string; size: number; part: string | null; opens: boolean };

export type Message = {
  id: string;
  date: number;
  fromName: string;
  fromEmail: string;
  to: string;
  cc: string;
  snippet: string;
  html: string | null;
  text: string | null;
  files: Attachment[];
  mine: boolean;
};

/** Until it is `whole`, the messages have only their first words. */
export type Conversation = { id: string; subject: string; unread: boolean; whole: boolean; messages: Message[] };
export type Status = { email: string | null; hasKey: boolean };
export type Key = { id: string; secret: string };
export type Failure = { kind: 'signed-out' | 'cancelled' | 'offline' | 'google' | 'ai' | 'update' | 'internal'; message: string };

/** Everything the screens need. The app talks to Gmail through Rust; sample mail lives in memory. */
export interface Backend {
  sample: boolean;
  status(): Promise<Status>;
  signIn(key: Key | null): Promise<void>;
  cancelSignIn(): Promise<void>;
  signOut(): Promise<void>;
  inbox(): Promise<Rows>;
  /** What is put off, soonest first. */
  putOff(): Promise<Row[]>;
  labels(): Promise<Label[]>;
  /** Brings in the next stretch of older inbox mail. */
  older(): Promise<void>;
  /** Mail on this computer. */
  searchSaved(typed: string): Promise<Row[]>;
  /** The whole mailbox at Gmail. */
  search(typed: string, count: number): Promise<Rows>;
  /** What is on this computer. */
  conversation(id: string): Promise<Conversation | null>;
  /** With the full text, from Gmail if needed. */
  wholeConversation(id: string): Promise<Conversation | null>;
  /** Pictures placed in a message's text, by the name the text uses for them. */
  pictures(message: string): Promise<Record<string, string>>;
  /** Saves to Downloads and gives the name used there. */
  saveFile(message: string, part: string, open: boolean): Promise<string>;
  showFile(message: string, part: string): Promise<void>;
  sync(): Promise<void>;
  /** Whether something waits because Google limits how much Ada may fetch per minute. */
  heldUp(): Promise<boolean>;
  setArchived(id: string, archived: boolean): Promise<void>;
  markRead(id: string): Promise<void>;
  setStarred(id: string, starred: boolean): Promise<void>;
  setLabel(id: string, label: string, on: boolean): Promise<void>;
  makeLabel(name: string): Promise<Label>;
  /** Puts mail off until then. Null puts it back where it was. */
  setLater(id: string, until: number | null): Promise<void>;
  /** Puts it in the inbox as if it had arrived at `at`. */
  bringBack(id: string, at: number): Promise<void>;
  adaState(): Promise<AdaState>;
  setSorting(on: boolean): Promise<void>;
  setModel(model: string): Promise<void>;
  setLocal(on: boolean): Promise<void>;
  /** What Ollama has on this computer. Fails when it is not running. */
  localModels(): Promise<{ name: string; size: number }[]>;
  /** An empty name leaves the sorting to the other computers. */
  setLocalModel(model: string): Promise<void>;
  /** Fails when Anthropic does not accept the key. An empty one removes it. */
  setClaudeKey(key: string): Promise<void>;
  /** Corrects how Ada sorted a mail. */
  resort(id: string, kind: string): Promise<void>;
  onChange(run: () => void): () => void;
}

export const inApp = isTauri();

export const gmail: Backend = {
  sample: false,
  status: () => invoke('status'),
  signIn: (key) => invoke('sign_in', { key }),
  cancelSignIn: () => invoke('cancel_sign_in'),
  signOut: () => invoke('sign_out'),
  inbox: () => invoke('inbox'),
  putOff: () => invoke('put_off'),
  labels: () => invoke('labels'),
  conversation: (id) => invoke('conversation', { id }),
  wholeConversation: (id) => invoke('whole_conversation', { id }),
  older: () => invoke('older'),
  searchSaved: (typed) => invoke('search_saved', { typed }),
  search: (typed, count) => invoke('search', { typed, count }),
  pictures: (message) => invoke('pictures', { message }),
  saveFile: (message, part, open) => invoke('save_file', { message, part, open }),
  showFile: (message, part) => invoke('show_file', { message, part }),
  sync: () => invoke('sync'),
  heldUp: () => invoke('held_up'),
  setArchived: (id, archived) => invoke('set_archived', { id, archived }),
  markRead: (id) => invoke('mark_read', { id }),
  setStarred: (id, starred) => invoke('set_starred', { id, starred }),
  setLabel: (id, label, on) => invoke('set_label', { id, label, on }),
  makeLabel: (name) => invoke('make_label', { name }),
  setLater: (id, until) => invoke('set_later', { id, until }),
  bringBack: (id, at) => invoke('bring_back', { id, at }),
  adaState: () => invoke('ada_state'),
  setSorting: (on) => invoke('set_sorting', { on }),
  setLocal: (on) => invoke('set_local', { on }),
  localModels: () => invoke('local_models'),
  setLocalModel: (model) => invoke('set_local_model', { model }),
  setModel: (model) => invoke('set_model', { model }),
  setClaudeKey: (key) => invoke('set_claude_key', { key }),
  resort: (id, kind) => invoke('resort', { id, kind }),
  onChange(run) {
    const stop = listen('mail-changed', run);
    return () => void stop.then((f) => f());
  },
};

export function failure(e: unknown): Failure {
  if (e && typeof e === 'object' && 'kind' in e && 'message' in e) return e as Failure;
  return { kind: 'internal', message: String(e) };
}

/** Opens a link in the person's own browser. Mail can only open web and mail addresses. */
/** Makes the title bar match the screen on Windows. `dark` is null while Ada follows the system. */
export function colorFrame(dark: boolean | null, canvas: string, edge: string) {
  if (inApp) void invoke('color_frame', { dark, canvas, edge }).catch(() => {});
}

export function openLink(href: string) {
  if (!/^(https?|mailto):/i.test(href)) return;
  if (inApp) void openUrl(href).catch(() => {});
  else window.open(href, '_blank', 'noopener,noreferrer');
}
