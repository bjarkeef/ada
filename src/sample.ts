import type { AdaState, Backend, Conversation, Label, Message, Row } from './backend';

const HOUR = 3_600_000;
const ME = 'you@example.com';

type Mail = [from: string, email: string, hoursAgo: number, text: string, html?: string, files?: string[]];

const newsletter = `<html><head><style>.k{color:#0b6b52;font-size:12px;letter-spacing:.04em}</style></head>
<body bgcolor="#f1efe9"><table width="100%" cellpadding="0" cellspacing="0"><tr><td align="center" style="padding:32px 16px">
<table width="560" style="background:#ffffff;font-family:Georgia,serif;color:#222222" cellpadding="32"><tr><td>
<div class="k">ISSUE 212</div><h1 style="font-size:28px;margin:8px 0 16px">Forms people finish</h1>
<img src="https://images.example.com/header.png" width="496" height="120" alt="Cover picture">
<p style="font-size:16px;line-height:26px">Three small changes that made a checkout easier to complete, and one that made it worse.</p>
<p style="font-size:16px;line-height:26px"><a href="https://example.com/issue-212" style="color:#0b6b52">Read the issue</a></p>
</td></tr></table></td></tr></table></body></html>`;

const reply = `<div>The new shots look great on the shop page, thank you.</div><div><br></div><div>One question: can the
<b>dark roast</b> come first in the list?</div><div><br></div><div>Sofie</div><br><div class="gmail_quote"><div>On Mon, you wrote:</div>
<blockquote class="gmail_quote" style="margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex">The photos are in place on the test site. Have a look when you can.</blockquote></div>`;

// Every person and company here is invented.
const THREADS: [id: string, subject: string, unread: boolean, mails: Mail[]][] = [
  ['launch', 'Can we push the launch?', true, [
    ['Sofie Krag', 'sofie@norhavn.example', 190, 'The shop pages look great. We are still on track for the 11th on our side.\n\nSofie'],
    ['You', ME, 170, 'Good to hear. I will have the checkout ready for testing on the 5th.'],
    ['Sofie Krag', 'sofie@norhavn.example', 150, 'Perfect. I will ask two people from the café to test it with me.'],
    ['You', ME, 146, 'Good idea. The more thumbs, the better.'],
    ['Sofie Krag', 'sofie@norhavn.example', 1, 'Morning!\n\nBad news from our photographer: the new packaging shots will not be ready until the second week of January. Could we push the launch to Monday the 18th? I would rather wait than launch with the old bags.\n\nDoes that wreck your schedule?\n\nSofie'],
  ]],
  ['booking', 'Booking page for the studio', true, [
    ['Henrik Lund', 'henrik@atelierlund.example', 2, 'Hello,\n\nPeople keep calling to book studio tours and I am losing half my mornings to the phone. What would it cost to add a page where they can pick a time themselves? Nothing fancy.\n\nBest,\nHenrik'],
  ]],
  ['photos', 'Re: Product photos', false, [
    ['You', ME, 28, 'The photos are in place on the test site. Have a look when you can.'],
    ['Sofie Krag', 'sofie@norhavn.example', 21, 'The new shots look great on the shop page, thank you.', reply, ['price list.pdf']],
  ]],
  ['february', 'Looking for a developer in February', true, [
    ['Marta Riis', 'marta@foldstudio.example', 26, 'Hi there,\n\nSofie at Norhavn gave me your name and could not stop praising you. We are a small design studio and need someone to build a client site in February, probably three weeks of work.\n\nAre you available, and could we talk?\n\nMarta'],
  ]],
  ['forms', 'Forms people finish', false, [['Frontend Weekly', 'hello@frontendweekly.example', 30, 'Three small changes that made a checkout easier to complete.', newsletter]]],
  ['invoice', 'Invoice 1042', false, [
    ['You', ME, 620, 'Hi Jonas,\n\nHere is invoice 1042 for the November work, €2,400 in total, due on 14 December.\n\nThanks for a good month!', undefined, ['invoice-1042.pdf']],
    ['Jonas Vib', 'jonas@tiderentals.example', 600, 'Got it, thanks. I will pass it on to accounting.'],
  ]],
  ['hosting', 'Your receipt for December', false, [['Harbour Hosting', 'billing@harbourhosting.example', 52, 'Thank you for your payment of €24.00. Your next payment is due on 24 January.']]],
  ['backup', 'Backup finished', false, [['Harbour Hosting', 'status@harbourhosting.example', 55, 'The weekly backup of norhavn.example finished without errors.']]],
];

/** How the sample mail is sorted. */
const SORTED: Record<string, [kind: string, line: string]> = {
  launch: ['reply', 'Sofie asks to move the launch to Monday the 18th'],
  booking: ['reply', 'Henrik wants a price for a booking page'],
  photos: ['reply', 'Sofie wants the dark roast first in the list'],
  february: ['lead', 'Marta needs a developer for three weeks in February'],
  invoice: ['overdue', 'Invoice 1042 to Jonas is still unpaid'],
  forms: ['newsletter', 'Three small changes to a checkout'],
  hosting: ['receipt', 'Harbour Hosting was paid €24.00'],
  backup: ['notice', 'The weekly backup finished'],
};

const OLD: [who: string, email: string, subject: string, text: string, file?: string][] = [
  ['Jonas Vib', 'jonas@tiderentals.example', 'Invoice', 'Here is my invoice for last month. Thank you for the work.\n\nJonas', 'invoice.pdf'],
  ['Sofie Krag', 'sofie@norhavn.example', 'Texts for the shop', 'I have rewritten the texts for three of the coffees. Can you put them in this week?', 'coffee texts.docx'],
  ['Frontend Weekly', 'hello@frontendweekly.example', 'Smaller pictures, same quality', 'A short guide to picture formats, and when each one is worth it.'],
  ['Henrik Lund', 'henrik@atelierlund.example', 'Opening hours in the summer', 'We close at three in July. Could you change it on the front page?'],
  ['Harbour Hosting', 'billing@harbourhosting.example', 'Your receipt', 'Thank you for your payment of €24.00.'],
  ['Marta Riis', 'marta@foldstudio.example', 'Coffee in the spring', 'I will be in town in April. Shall we meet and talk about working together?'],
];

type Saved = Omit<Conversation, 'unread'>;

/** Older conversations that arrive as you scroll. The ones filed away turn up only in a search. */
const older = (now: number) =>
  Array.from({ length: 96 }, (_, i) => {
    const [name, email, subject, text, file] = OLD[i % OLD.length];
    const numbered = subject === 'Invoice' ? `Invoice ${1041 - i / OLD.length}` : subject;
    const thread: Saved = {
      id: `old-${i}`,
      subject: numbered,
      whole: true,
      messages: [{
        id: `old-${i}-0`, date: now - (700 + i * 53) * HOUR, fromName: name, fromEmail: email, to: ME, cc: '',
        snippet: text.replace(/\s+/g, ' '), text, html: null, files: file ? [attachment(file, 0)] : [], mine: false,
      }],
    };
    return { thread, filed: i % OLD.length === 0 };
  });

const attachment = (name: string, i: number) => ({ name, size: 84_000 + name.length * 9_100, part: String(i + 1), opens: true });
const pause = (ms: number) => new Promise((done) => setTimeout(done, ms));

/** Mail to try Ada with. It starts fresh each time and never leaves the window. */
export function sampleBackend(): Backend {
  const now = Date.now();
  const archived = new Set<string>();
  const later = new Map<string, number>();
  const back = new Map<string, number>();
  const starred = new Set(['february']);
  const labels: Label[] = [{ id: 'Label_1', name: 'Norhavn' }, { id: 'Label_2', name: 'Paperwork' }];
  const labelled = new Map([['launch', ['Label_1']], ['photos', ['Label_1']], ['invoice', ['Label_2']]]);
  const sorted = new Map(Object.entries(SORTED).map(([id, [kind, line]]) => [id, { kind, line }]));
  const ada: AdaState = { sorts: true, local: false, localModel: null, model: '', hasKey: false, unsorted: 0, notSorted: null, matches: false, notMatched: null };
  const unread = new Set(THREADS.filter((t) => t[2]).map((t) => t[0]));
  const threads = new Map<string, Saved>(
    THREADS.map(([id, subject, , mails]) => [
      id,
      {
        id,
        subject,
        whole: true,
        messages: mails.map(([fromName, fromEmail, ago, text, html, files], i): Message => ({
          id: `${id}-${i}`,
          date: now - ago * HOUR,
          fromName,
          fromEmail,
          to: fromEmail === ME ? '' : ME,
          cc: '',
          snippet: text.replace(/\s+/g, ' '),
          text,
          html: html ?? null,
          files: (files ?? []).map(attachment),
          mine: fromEmail === ME,
        })),
      },
    ]),
  );
  const oldest = older(now);
  oldest.forEach(({ thread, filed }) => {
    threads.set(thread.id, thread);
    if (filed) archived.add(thread.id);
  });
  let reached = threads.size - oldest.length;
  const row = (t: Saved): Row => {
    const last = t.messages[t.messages.length - 1];
    const other = t.messages.findLast((m) => !m.mine) ?? last;
    return {
      id: t.id,
      sender: other.fromName,
      subject: t.subject,
      snippet: last.snippet,
      date: last.date,
      unread: unread.has(t.id),
      count: t.messages.length,
      inInbox: !archived.has(t.id) && !later.has(t.id),
      starred: starred.has(t.id),
      labels: labelled.get(t.id) ?? [],
      later: later.get(t.id) ?? null,
      back: back.get(t.id) ?? null,
      sorted: (ada.sorts && sorted.get(t.id)) || null,
    };
  };
  const newest = (list: Saved[]) => list.map(row).sort((a, b) => b.date - a.date);
  const arrived = (r: Row) => Math.max(r.date, r.back ?? 0);
  const wake = () => {
    for (const [id, until] of later) {
      if (until > Date.now()) continue;
      later.delete(id);
      back.set(id, until);
    }
  };
  const find = (typed: string, list: Saved[]) => {
    const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
    return newest(list.filter((t) => {
      const text = JSON.stringify([t.subject, t.messages.map((m) => [m.fromName, m.fromEmail, m.text, m.files.map((f) => f.name)])]).toLowerCase();
      return words.every((w) =>
        w.startsWith('from:') ? t.messages.some((m) => `${m.fromName} ${m.fromEmail}`.toLowerCase().includes(w.slice(5)))
          : w === 'is:starred' ? starred.has(t.id)
          : w === 'has:attachment' ? t.messages.some((m) => m.files.length)
            : text.includes(w));
    }));
  };
  const read = async (id: string) => {
    const t = threads.get(id);
    return t ? { ...t, unread: unread.has(id) } : null;
  };
  return {
    sample: true,
    status: async () => ({ email: ME, hasKey: false }),
    signIn: async () => {},
    cancelSignIn: async () => {},
    signOut: async () => {},
    sync: async () => wake(),
    heldUp: async () => false,
    inbox: async () => ({
      rows: newest([...threads.values()].slice(0, reached)).filter((r) => r.inInbox).sort((a, b) => arrived(b) - arrived(a)),
      more: reached < threads.size,
    }),
    putOff: async () => newest([...threads.values()].filter((t) => later.has(t.id))).sort((a, b) => a.later! - b.later!),
    labels: async () => [...labels],
    older: async () => {
      await pause(500);
      reached = Math.min(threads.size, reached + 24);
    },
    searchSaved: async (typed) => find(typed, [...threads.values()].slice(0, reached)),
    search: async (typed, count) => {
      await pause(350);
      const rows = find(typed, [...threads.values()]);
      return { rows: rows.slice(0, count), more: rows.length > count };
    },
    pictures: async () => ({}),
    saveFile: async () => {
      throw { kind: 'google', message: 'This is sample mail, so there is no real file to fetch.' };
    },
    showFile: async () => {},
    conversation: read,
    wholeConversation: read,
    setArchived: async (id, on) => {
      later.delete(id);
      if (on) archived.add(id);
      else archived.delete(id);
    },
    setStarred: async (id, on) => void (on ? starred.add(id) : starred.delete(id)),
    setLabel: async (id, label, on) => {
      const rest = (labelled.get(id) ?? []).filter((l) => l !== label);
      labelled.set(id, on ? [...rest, label] : rest);
    },
    makeLabel: async (name) => {
      const label = { id: `Label_${labels.length + 1}`, name };
      labels.push(label);
      return label;
    },
    setLater: async (id, until) => {
      back.delete(id);
      archived.delete(id);
      if (until) later.set(id, until);
      else later.delete(id);
    },
    bringBack: async (id, at) => {
      later.delete(id);
      archived.delete(id);
      back.set(id, at);
    },
    adaState: async () => ({ ...ada }),
    setSorting: async (on) => void (ada.sorts = on),
    setModel: async () => {},
    setLocal: async () => {},
    localModels: async () => [],
    setLocalModel: async () => {},
    setClaudeKey: async () => {},
    resort: async (id, kind) => void sorted.set(id, { kind, line: sorted.get(id)?.line ?? '' }),
    markRead: async (id) => void unread.delete(id),
    onChange: () => () => {},
  };
}
