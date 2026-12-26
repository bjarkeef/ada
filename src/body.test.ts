import { describe, expect, it } from 'vitest';
import { buildBody, splitQuote } from './body';
import { shortDate } from './dates';
import { fileSize } from './Files';
import { merge } from './Search';
import { readKey } from './Welcome';

const colors = { ink: '#111', quiet: '#222', link: '#333' };
const build = (html: string, show = { images: false, quoted: false }) => buildBody({ html, text: null }, show, colors);

describe('mail bodies', () => {
  it('removes anything that runs or redirects', () => {
    const { doc } = build(
      '<meta http-equiv="refresh" content="0;url=https://evil.example"><base href="https://evil.example">' +
        '<script>alert(1)</script><p onclick="alert(2)">Hi</p><a href="javascript:alert(3)">x</a><form action="https://evil.example"><input></form><iframe src="https://evil.example"></iframe>',
    );
    expect(doc).toContain('Hi');
    expect(doc).not.toMatch(/alert|evil\.example|<script|<form|<iframe/);
  });

  it('cannot break out of the style block or loosen the policy', () => {
    const { doc } = build('<style>p{color:red}</style><meta http-equiv="Content-Security-Policy" content="default-src *"><p>Hi</p>');
    expect(doc.match(/Content-Security-Policy/g)).toHaveLength(1);
    expect(doc).toContain('p{color:red}');
  });

  it('blocks remote images until asked', () => {
    const html = '<p>Hi</p><img src="http://t.example/pixel.gif">';
    const off = build(html);
    expect(off.images).toBe(true);
    expect(off.doc).toMatch(/img-src data:"/);
    const on = build(html, { images: true, quoted: false });
    expect(on.images).toBe(false);
    expect(on.doc).toContain('https://t.example/pixel.gif');
    expect(build('<div style="background:url(&quot;https://t.example/a&quot;)">x</div>').images).toBe(true);
    expect(build('<p>See https://example.com</p>').images).toBe(false);
  });

  it('gives designed mail its own white page and lets simple mail follow the theme', () => {
    expect(build('<body bgcolor="#eee"><p>Hi</p></body>').ownLook).toBe(true);
    expect(build('<div dir="ltr">Hi <b>there</b></div>').ownLook).toBe(false);
  });

  it('folds quoted mail but never a forward or the whole message', () => {
    const reply = '<p>Yes</p><div class="gmail_quote">On Monday<blockquote class="gmail_quote">Old</blockquote></div>';
    expect(build(reply).quoted).toBe(true);
    expect(build(reply).doc).not.toContain('Old');
    expect(build(reply, { images: false, quoted: true }).doc).toContain('Old');
    expect(build('<p>FYI</p><div class="gmail_quote">---------- Forwarded message ---------<p>News</p></div>').doc).toContain('News');
    expect(build('<blockquote type="cite">Only this</blockquote>').doc).toContain('Only this');
  });

  it('puts in pictures that came with the message', () => {
    const mail = { html: '<p>Hi</p><img src="cid:logo%40x"><img src="cid:other">', text: null };
    const show = { images: false, quoted: false };
    const before = buildBody(mail, show, colors);
    expect(before).toMatchObject({ placed: true, images: false });
    expect(before.doc).not.toContain('cid:');
    expect(buildBody(mail, show, colors, { 'logo@x': 'data:image/png;base64,aGk=' }).doc).toContain('src="data:image/png;base64,aGk="');
    expect(build('<p>Hi</p>').placed).toBe(false);
  });

  it('escapes plain text and links addresses', () => {
    const { doc } = buildBody({ html: null, text: '<b>1 < 2</b> https://a.example/x?a=1&b=2.' }, { images: false, quoted: false }, colors);
    expect(doc).toContain('&#60;b&#62;1 &#60; 2');
    expect(doc).toContain('<a href="https://a.example/x?a=1&#38;b=2">');
  });
});

it('splits plain quotes', () => {
  expect(splitQuote('Fine.\r\n\r\nOn Mon 5 Jan 2026, Sofie Krag\r\n<s@x.dk> wrote:\r\n> Hello\r\n>\r\n> Bye')).toEqual({
    text: 'Fine.',
    quote: 'On Mon 5 Jan 2026, Sofie Krag\n<s@x.dk> wrote:\n> Hello\n>\n> Bye',
  });
  expect(splitQuote('> only a quote').quote).toBe('');
  expect(splitQuote('No quote here:').text).toBe('No quote here:');
});

it('joins search results', () => {
  const row = (id: string, date: number) => ({ id, date, sender: '', subject: '', snippet: '', unread: false, count: 1, inInbox: true, starred: false, labels: [], later: null, back: null, sorted: null });
  expect(merge([row('a', 1), row('b', 3)], [row('b', 3), row('c', 2)]).map((r) => r.id)).toEqual(['b', 'c', 'a']);
});

it('writes file sizes', () => {
  expect([0, 12, 84_000, 2_460_000].map(fileSize)).toEqual(['', '1 KB', '84 KB', '2.5 MB']);
});

it('shortens dates', () => {
  const now = new Date(2026, 11, 26, 12);
  expect(shortDate(new Date(2026, 11, 26, 9, 5).getTime(), now)).toBe('09:05');
  expect(shortDate(new Date(2026, 11, 25, 23).getTime(), now)).toBe('Fri');
  expect(shortDate(new Date(2026, 11, 14).getTime(), now)).toBe('14 Dec');
  expect(shortDate(new Date(2025, 11, 14).getTime(), now)).toBe('14 Dec 2025');
});

it('reads Google key files', () => {
  expect(readKey('{"installed":{"client_id":"a","client_secret":"b"}}')).toEqual({ id: 'a', secret: 'b' });
  expect(readKey('{"web":{"client_id":"a","client_secret":"b"}}')).toBeNull();
  expect(readKey('nope')).toBeNull();
});
