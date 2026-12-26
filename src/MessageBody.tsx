import { useEffect, useMemo, useRef, useState } from 'react';
import { openLink, type Message } from './backend';
import { buildBody } from './body';

const DARK = { ink: '#f2f4f5', quiet: '#a6aeb5', link: '#8fb8e8' };
const LIGHT = { ink: '#121517', quiet: '#4f585f', link: '#1f62ad' };

type Props = {
  message: Message;
  dark: boolean;
  onPictures(message: string): Promise<Record<string, string>>;
  onKey(e: KeyboardEvent): void;
};

export function MessageBody({ message, dark, onPictures, onKey }: Props) {
  const [pictures, setPictures] = useState<Record<string, string>>();
  const [missing, setMissing] = useState(false);
  const [images, setImages] = useState(false);
  const [quoted, setQuoted] = useState(false);
  const frame = useRef<HTMLIFrameElement>(null);
  const body = useMemo(
    () => buildBody(message, { images, quoted }, dark ? DARK : LIGHT, pictures),
    [message, images, quoted, dark, pictures],
  );

  useEffect(() => {
    if (!body.placed || pictures) return;
    let live = true;
    onPictures(message.id).then((p) => live && setPictures(p), () => live && setMissing(true));
    return () => void (live = false);
  }, [body.placed, pictures, message.id, onPictures]);

  const ready = () => {
    const page = frame.current?.contentDocument;
    if (!page?.body) return;
    const fit = () => {
      if (frame.current) frame.current.style.height = `${Math.ceil(page.documentElement.getBoundingClientRect().height)}px`;
    };
    fit();
    // The observer goes away with the page it watches.
    new ResizeObserver(fit).observe(page.documentElement);
    const follow = (e: Event) => {
      const link = (e.target as Element | null)?.closest?.('a[href]');
      if (!link) return;
      e.preventDefault();
      openLink(link.getAttribute('href')!);
    };
    page.addEventListener('click', follow);
    page.addEventListener('auxclick', follow);
    // Shortcuts keep working after a click inside a message.
    page.addEventListener('keydown', onKey);
  };

  return (
    <>
      {body.images && (
        <p className="blocked">
          Images are off, so the sender cannot see that you opened this.
          <button className="quiet" onClick={() => setImages(true)}>Show images</button>
        </p>
      )}
      {missing && <p className="blocked">Pictures in this message could not be loaded.</p>}
      <iframe
        ref={frame}
        className="body"
        data-own-look={body.ownLook}
        title={`Message from ${message.fromName}`}
        // WebKit (the Mac window) ignores even our own listeners in a frame without allow-scripts, which would break links
        // and shortcuts. Scripts from the mail stay blocked by the page's policy and by the cleaning in body.ts.
        sandbox="allow-same-origin allow-scripts"
        srcDoc={body.doc}
        onLoad={ready}
      />
      {body.quoted && (
        <button className="quiet quote" aria-expanded={quoted} onClick={() => setQuoted(!quoted)}>
          {quoted ? 'Hide earlier mail' : 'Show earlier mail'}
        </button>
      )}
    </>
  );
}
