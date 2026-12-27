// Stands in for Google, and for the AI that sorts mail, while developing, so Ada can be run without an account.
//   node scripts/fake-google.mjs
//   ADA_FAKE_GOOGLE=http://127.0.0.1:8787 npm run app
// Any client ID and secret work. The mail is invented.
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';

const PORT = 8787;
/** NO_DRIVE=1 acts like someone who did not allow Google Drive. */
const { NO_DRIVE, NO_OLLAMA } = process.env;
const ME = 'you@example.com';
const now = Date.now();
const b64 = (s) => Buffer.from(s).toString('base64url');
let history = 100;
const changes = [];

const PEOPLE = ['Sofie Krag', 'Henrik Lund', 'Marta Riis', 'Jonas Vib', 'Ida Falk', 'Peter Holt'];
const SUBJECTS = ['Can we push the launch?', 'Booking page for the studio', 'Looking for a developer in February', 'Invoice 1042', 'Proposal for the yoga site', 'New photos of the office'];

function message(id, from, subject, ago, text, html) {
  const headers = [{ name: 'From', value: from }, { name: 'To', value: ME }, { name: 'Subject', value: subject }];
  return {
    id,
    labelIds: ['INBOX'],
    snippet: text.slice(0, 120).replace(/\n+/g, ' ').replace(/'/g, '&#39;'),
    internalDate: String(now - ago * 3_600_000),
    payload: {
      mimeType: 'multipart/alternative',
      headers,
      parts: [
        { mimeType: 'text/plain', body: { data: b64(text) } },
        ...(html ? [{ mimeType: 'text/html', body: { data: b64(html) } }] : []),
      ],
    },
  };
}

const threads = new Map();
for (let i = 0; i < 900; i++) {
  const who = PEOPLE[i % 6];
  const from = `${who} <${who.split(' ')[0].toLowerCase()}@example.com>`;
  const id = `t${i}`;
  const first = message(`${id}a`, from, SUBJECTS[i % 6], i * 9 + 5, `Hi,\n\nIt's ${who.split(' ')[0]}. Do you have a moment this week?\n\nSee https://example.com/plan`);
  const second = message(`${id}b`, from, `Re: ${SUBJECTS[i % 6]}`, i * 9 + 1, 'One more thing.',
    '<div>One more thing: <a href="https://example.com/more">read this</a>.</div><script>document.title="broken"</script><img src="https://example.com/pixel.gif"><div class="gmail_quote"><blockquote>Do you have a moment this week?</blockquote></div>');
  if (i % 3 === 0) second.labelIds.push('UNREAD');
  threads.set(id, { id, messages: i % 2 ? [first] : [first, second] });
  // Every seventh is filed away, so only a search finds it.
  if (i % 7 === 6) for (const m of threads.get(id).messages) m.labelIds = m.labelIds.filter((l) => l !== 'INBOX');
}

// A long one that you answered last. An older message in it is still unread.
const long = [40, 30, 20, 10, 3].map((ago, i) => message(`long${i}`, 'Ida Falk <ida@example.com>', `${i ? 'Re: ' : ''}Plan for the workshop`, ago, `This is part ${i + 1} of the plan for the workshop.`));
long[2].labelIds.push('UNREAD');
const answer = message('long5', `You <${ME}>`, 'Re: Plan for the workshop', 0.5, 'Thank you, that all works for me.');
answer.labelIds = ['SENT'];
threads.set('long', { id: 'long', messages: [...long, answer] });

// One conversation with files, a program, and a picture placed in the text.
const PIXEL = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
const files = new Map([['f1', b64('Invented price list\n')], ['f2', b64('not a real program')], ['f3', Buffer.from(PIXEL, 'base64').toString('base64url')]]);
const withFiles = message('filesa', 'Sofie Krag <sofie@example.com>', 'Price list and a picture', 0, 'The price list is attached.',
  '<p>The price list is attached. This is the new green:</p><img src="cid:color@example" width="120" height="60"><p>Sofie</p>');
withFiles.payload = {
  mimeType: 'multipart/mixed', partId: '', headers: withFiles.payload.headers,
  parts: [
    { ...withFiles.payload.parts[1], partId: '0' },
    { partId: '1', mimeType: 'text/plain', filename: 'price list.txt', body: { attachmentId: 'f1', size: 20 } },
    { partId: '2', mimeType: 'application/octet-stream', filename: 'setup.exe', body: { attachmentId: 'f2', size: 2_400_000 } },
    { partId: '3', mimeType: 'image/png', filename: 'color.png', headers: [{ name: 'Content-ID', value: '<color@example>' }], body: { attachmentId: 'f3', size: 70 } },
  ],
};
threads.set('files', { id: 'files', messages: [withFiles] });
const labels = [{ id: 'INBOX', name: 'INBOX', type: 'system' }, { id: 'Label_1', name: 'Norhavn', type: 'user' }, { id: 'Label_2', name: 'Paperwork', type: 'user' }];
threads.get('t0').messages.forEach((m) => m.labelIds.push('Label_1'));
threads.get('t2').messages.at(-1).labelIds.push('STARRED');

/** The hidden folder in Google Drive, by file ID. */
const drive = new Map();
const about = ([id, text]) => ({ id, md5Checksum: createHash('md5').update(text).digest('hex') });

/** Sorts by the words in the subject. Any key works except "wrong". */
const KINDS = { launch: 'reply', booking: 'reply', developer: 'customer', invoice: 'overdue', proposal: 'task', photos: 'newsletter', new: 'notice', price: 'receipt' };
const sorted = (subject) => ({ kind: KINDS[Object.keys(KINDS).find((k) => subject.toLowerCase().includes(k))] ?? 'other', line: `This is about “${subject}”` });

const newest = (t) => Number(t.messages.at(-1).internalDate);
const text = (t) => JSON.stringify(t.messages.map((m) => [m.payload.headers, m.snippet])).toLowerCase();

// Google's limit: 6,000 units a minute, refused calls included.
const used = [];
const cost = (path, format) =>
  /attachments/.test(path) ? 20 : /messages\/\w+\/modify/.test(path) ? 5 : /messages\//.test(path) ? (format === 'full' ? 60 : 20) : /messages$/.test(path) ? 5 : /modify|threads$/.test(path) ? 10 : /threads\//.test(path) ? (format === 'full' ? 120 : 40) : 2;

createServer(async (req, res) => {
  const url = new URL(req.url, `http://127.0.0.1:${PORT}`);
  let body = '';
  for await (const part of req) body += part;
  const send = (value, status = 200) => {
    res.writeHead(status, { 'content-type': 'application/json' });
    res.end(JSON.stringify(value));
  };
  console.log(((Date.now() - now) / 1000).toFixed(1), req.method, url.pathname, url.search, url.pathname === '/token' ? '' : body);

  if (url.pathname === '/auth') {
    const back = new URL(url.searchParams.get('redirect_uri'));
    back.searchParams.set('code', 'code');
    back.searchParams.set('state', url.searchParams.get('state'));
    res.writeHead(302, { location: back.href });
    return res.end();
  }
  // curl -X POST http://127.0.0.1:8787/new?count=3 brings in new mail.
  if (url.pathname === '/new') {
    for (let i = 0; i < Number(url.searchParams.get('count') ?? 1); i++) {
      const id = `new${++history}`;
      const ago = (now - Date.now()) / 3_600_000;
      threads.set(id, { id, messages: [message(`${id}a`, 'Marta Riis <marta@example.com>', `New mail ${history}`, ago, 'This just came in.')] });
      changes.push({ at: history, id, added: true });
    }
    return send({});
  }
  if (url.pathname === '/token')
    return send({ access_token: 'access', refresh_token: 'refresh', expires_in: 3599, scope: `https://www.googleapis.com/auth/gmail.modify${NO_DRIVE ? '' : ' https://www.googleapis.com/auth/drive.appdata'}` });
  if (url.pathname === '/revoke') return send({});
  await new Promise((done) => setTimeout(done, 120));
  if (url.pathname.startsWith('/v1/')) {
    if (req.headers.authorization === 'Bearer wrong') return send({ type: 'error', error: { type: 'authentication_error', message: 'invalid x-api-key' } }, 401);
    if (url.pathname.startsWith('/v1/models/')) {
      const id = url.pathname.split('/').at(-1);
      return send({ type: 'model', id, display_name: id, created_at: '2026-01-01T00:00:00Z' });
    }
    const { model, messages } = JSON.parse(body);
    await new Promise((done) => setTimeout(done, 1500));
    const asked = messages[0].content;
    const mail = JSON.parse(typeof asked === 'string' ? asked : asked[0].text);
    return send({
      id: 'msg_1', type: 'message', role: 'assistant', model, stop_reason: 'end_turn', stop_sequence: null,
      content: [{ type: 'text', text: JSON.stringify(sorted(mail.subject)) }], usage: { input_tokens: 900, output_tokens: 40 },
    });
  }
  // Ollama. NO_OLLAMA=1 acts like a computer that has none.
  if (url.pathname.startsWith('/api/')) {
    if (NO_OLLAMA) return req.socket.destroy();
    if (url.pathname === '/api/tags') return send({ models: [{ name: 'gemma4:12b', size: 7_700_000_000 }, { name: 'gemma4:31b-cloud', size: 384 }] });
    if (url.pathname === '/api/show') return send({ capabilities: ['completion', 'thinking'] });
    await new Promise((done) => setTimeout(done, 800));
    return send({ message: { role: 'assistant', content: JSON.stringify(sorted(JSON.parse(JSON.parse(body).messages[1].content).subject)) }, done: true, done_reason: 'stop' });
  }
  const shared = url.pathname.match(/\/drive\/v3\/files(?:\/(\w+))?$/);
  if (shared) {
    if (req.method === 'POST') drive.set(`file${drive.size}`, '');
    if (req.method === 'PATCH') drive.set(shared[1], body);
    if (req.method === 'POST' || req.method === 'PATCH') return send(about([...drive].findLast(([id]) => !shared[1] || id === shared[1])));
    return shared[1] ? res.end(drive.get(shared[1])) : send({ files: [...drive].map(about) });
  }
  while (used[0]?.at < Date.now() - 60_000) used.shift();
  used.push({ at: Date.now(), units: cost(url.pathname, url.searchParams.get('format')) });
  if (used.reduce((sum, u) => sum + u.units, 0) > 6000) {
    console.log('REFUSED');
    return send({ error: { code: 403, message: 'User Rate Limit Exceeded', errors: [{ reason: 'userRateLimitExceeded' }] } }, 403);
  }
  if (url.pathname === '/gmail/profile') return send({ emailAddress: ME, historyId: String(history) });
  if (url.pathname === '/gmail/labels') {
    if (req.method === 'GET') return send({ labels });
    labels.push({ id: `Label_${labels.length}`, name: JSON.parse(body).name, type: 'user' });
    return send(labels.at(-1));
  }
  if (url.pathname === '/gmail/history') {
    const from = Number(url.searchParams.get('startHistoryId'));
    return send({ historyId: String(history), history: changes.filter((c) => c.at > from).map((c) => {
      const m = { id: 'x', threadId: c.id, labelIds: ['INBOX'] };
      return { messages: [m], ...(c.added ? { messagesAdded: [{ message: m }] } : {}) };
    }) });
  }
  if (url.pathname === '/gmail/threads') {
    const from = Number(url.searchParams.get('pageToken') ?? 0);
    const to = from + Number(url.searchParams.get('maxResults'));
    const words = url.searchParams.get('q')?.toLowerCase().split(/\s+/);
    const all = [...threads.values()]
      .filter((t) => (words ? words.every((w) => (w === 'is:starred' ? t.messages.some((m) => m.labelIds.includes('STARRED')) : text(t).includes(w.replace('from:', '')))) : t.messages.some((m) => m.labelIds.includes('INBOX'))))
      .sort((a, b) => newest(b) - newest(a));
    return send({ threads: all.slice(from, to).map(({ id }) => ({ id })), ...(to < all.length ? { nextPageToken: String(to) } : {}) });
  }
  if (url.pathname === '/gmail/messages') {
    const from = Number(url.searchParams.get('pageToken') ?? 0);
    const to = from + Number(url.searchParams.get('maxResults'));
    const all = [...threads.values()].flatMap((t) => t.messages.filter((m) => m.labelIds.includes('INBOX')).map((m) => ({ id: m.id, threadId: t.id, at: Number(m.internalDate) })));
    all.sort((a, b) => b.at - a.at);
    return send({ messages: all.slice(from, to).map(({ id, threadId }) => ({ id, threadId })), ...(to < all.length ? { nextPageToken: String(to) } : {}) });
  }
  const [, messageId, file] = url.pathname.match(/^\/gmail\/messages\/(\w+)(?:\/attachments\/(\w+))?$/) ?? [];
  if (file) return send({ data: files.get(file) });
  if (messageId) {
    const m = [...threads.values()].flatMap((t) => t.messages).find((x) => x.id === messageId);
    if (!m) return send({}, 404);
    return send(url.searchParams.get('format') === 'metadata' ? { ...m, payload: { mimeType: m.payload.mimeType, headers: m.payload.headers } } : m);
  }

  const change = (messages) => {
    const { addLabelIds = [], removeLabelIds = [] } = JSON.parse(body);
    for (const m of messages) m.labelIds = [...new Set([...m.labelIds, ...addLabelIds])].filter((l) => !removeLabelIds.includes(l));
  };
  const one = url.pathname.match(/^\/gmail\/messages\/(\w+)\/modify$/)?.[1];
  if (one) {
    const t = [...threads.values()].find((x) => x.messages.some((m) => m.id === one));
    if (!t) return send({}, 404);
    change(t.messages.filter((m) => m.id === one));
    changes.push({ at: ++history, id: t.id });
    return send({ id: one });
  }

  const [, id, action] = url.pathname.match(/^\/gmail\/threads\/(\w+)(\/modify)?$/) ?? [];
  const thread = threads.get(id);
  if (!thread) return send({}, 404);
  if (action) {
    change(thread.messages);
    changes.push({ at: ++history, id });
  }
  if (url.searchParams.get('format') === 'metadata')
    return send({ id, messages: thread.messages.map((m) => ({ ...m, payload: { mimeType: m.payload.mimeType, headers: m.payload.headers } })) });
  send(thread);
}).listen(PORT, '127.0.0.1', () => console.log(`Stand-in for Google on http://127.0.0.1:${PORT}`));
