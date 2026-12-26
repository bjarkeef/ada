import geist from '@fontsource-variable/geist/files/geist-latin-wght-normal.woff2?inline';
import DOMPurify from 'dompurify';

export type Colors = { ink: string; quiet: string; link: string };
export type Body = { doc: string; ownLook: boolean; quoted: boolean; images: boolean; placed: boolean };

const FORBID_TAGS = [
  'form', 'input', 'button', 'textarea', 'select', 'iframe', 'frame', 'frameset', 'object', 'embed',
  'video', 'audio', 'source', 'track', 'base', 'link', 'meta', 'svg', 'math', 'dialog',
];
const REMOTE = /(?:src|srcset|background)\s*=\s*["']?\s*(?:https?:)?\/\/|url\(\s*(?:["']|&quot;)?\s*(?:https?:)?\/\//i;
const LOOK = /\bbgcolor\s*=|background(?:-color)?\s*:|[\s;"'{]color\s*:|<font[^>]*\bcolor/i;
const FORWARDED = /^[-\s]*(?:forwarded message|begin forwarded message)/i;

const escape = (s: string) => s.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);

/**
 * Builds the page shown inside a message's sandboxed frame. Two separate things keep mail harmless: the HTML is
 * cleaned, and the page's own policy allows no scripts, and nothing remote until images are allowed.
 */
export function buildBody(
  mail: { html: string | null; text: string | null },
  show: { images: boolean; quoted: boolean },
  colors: Colors,
  pictures: Record<string, string> = {},
): Body {
  let styles = '';
  let content: string;
  let quoted = false;
  let ownLook = false;
  let images = false;
  let placed = false;

  if (mail.html?.trim()) {
    const root = DOMPurify.sanitize(mail.html, {
      WHOLE_DOCUMENT: true,
      RETURN_DOM: true,
      FORBID_TAGS,
      FORBID_ATTR: ['ping', 'autofocus'],
      ALLOW_DATA_ATTR: false,
    }) as HTMLElement;
    const quotes = [...root.querySelectorAll('.gmail_quote, blockquote[type=cite]')].filter(
      (q) => !q.parentElement?.closest('.gmail_quote, blockquote[type=cite]') && !FORWARDED.test(q.textContent?.trim() ?? ''),
    );
    // Hiding the quote must leave something to read.
    const rest = root.cloneNode(true) as HTMLElement;
    rest.querySelectorAll('.gmail_quote, blockquote[type=cite], style').forEach((q) => q.remove());
    quoted = quotes.length > 0 && !!rest.textContent?.trim();
    if (quoted && !show.quoted) quotes.forEach((q) => q.remove());

    root.querySelectorAll('img[src^="http:" i]').forEach((i) => {
      i.setAttribute('src', i.getAttribute('src')!.replace(/^http:/i, 'https:'));
    });
    // Pictures that came inside the message. They are not remote, so they need no permission.
    root.querySelectorAll('img[src^="cid:" i]').forEach((i) => {
      placed = true;
      const picture = pictures[contentId(i.getAttribute('src')!)];
      if (picture) i.setAttribute('src', picture);
      else i.removeAttribute('src');
    });
    styles = [...root.querySelectorAll('style')].map((s) => {
      s.remove();
      return s.textContent ?? '';
    }).join('\n');
    const body = root.querySelector('body');
    content = body ? body.outerHTML : root.innerHTML;
    const all = content + styles;
    images = REMOTE.test(all);
    ownLook = LOOK.test(content) || LOOK.test(styles);
  } else {
    const split = splitQuote(mail.text ?? '');
    quoted = !!split.quote;
    content = `<body>${linkify(show.quoted && split.quote ? `${split.text}\n\n${split.quote}` : split.text)}</body>`;
    styles = 'body{white-space:pre-wrap}';
  }

  const csp = `default-src 'none'; script-src 'none'; style-src 'unsafe-inline'; font-src data:; img-src data:${show.images ? ' https:' : ''}`;
  const look = ownLook
    ? 'html{background:#fff;color:#121517}body{margin:0;padding:16px;box-sizing:border-box}'
    : `html{background:transparent;color:${colors.ink}}body{margin:0}a{color:${colors.link}}blockquote{color:${colors.quiet}}`;
  // The frame cannot reach the app's own files, so the font travels inside the page.
  const font = ownLook ? '' : `@font-face{font-family:Geist;font-weight:100 900;src:url(${geist})}`;
  const doc = `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${csp}">
<meta name="referrer" content="no-referrer"><style>${font}${look}
html{font:16px/26px Geist,"Segoe UI",system-ui,sans-serif;overflow-x:auto;overflow-y:hidden}
body{overflow-wrap:anywhere}img{max-width:100%;height:auto}pre{white-space:pre-wrap}</style>
<style>${styles.replace(/<\/style/gi, '')}</style></head>${content}</html>`;
  return { doc, ownLook, quoted, images: images && !show.images, placed };
}

function contentId(src: string): string {
  const id = src.slice(4);
  try {
    return decodeURIComponent(id);
  } catch {
    return id;
  }
}

/** Splits a plain reply from the older mail quoted under it. */
export function splitQuote(raw: string): { text: string; quote: string } {
  const text = raw.replace(/\r\n/g, '\n').trimEnd();
  const lines = text.split('\n');
  let start = lines.length;
  while (start > 0 && (/^>/.test(lines[start - 1]) || !lines[start - 1].trim())) start--;
  if (!lines.slice(start).some((l) => l.startsWith('>'))) return { text, quote: '' };
  // Take the "On Monday, Sofie wrote:" line along. Mail programs sometimes wrap it onto two lines.
  if (start > 0 && /:\s*$/.test(lines[start - 1])) {
    start--;
    if (start > 0 && !/\d/.test(lines[start]) && /\d/.test(lines[start - 1]) && lines[start - 1].trim()) start--;
  }
  const own = lines.slice(0, start).join('\n').trimEnd();
  return own.trim() ? { text: own, quote: lines.slice(start).join('\n').trim() } : { text, quote: '' };
}

function linkify(text: string): string {
  return text
    .split(/(https?:\/\/[^\s<>"]*[^\s<>".,;:!?)\]'])/g)
    .map((part, i) => (i % 2 ? `<a href="${escape(part)}">${escape(part)}</a>` : escape(part)))
    .join('');
}
