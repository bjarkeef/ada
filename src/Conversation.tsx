import { useState } from 'react';
import type { Conversation as Thread, Message } from './backend';
import { longDate, shortDate } from './dates';
import { backOn } from './later';
import { Files, type OnFile } from './Files';
import { MessageBody } from './MessageBody';

type Props = {
  thread: Thread;
  dark: boolean;
  heldUp: boolean;
  /** Why the full text is missing, once getting it has failed. */
  problem?: string;
  onRetry(): void;
  /** Where Back leads. */
  back: 'Today' | 'Inbox' | 'Search';
  onBack(): void;
  onNext(): void;
  onArchive?: () => void;
  /** The button opens a menu, which needs to know where it is. */
  onLater(): void;
  onLabels(): void;
  onStar(): void;
  starred: boolean;
  tags: string[];
  later: number | null;
  onFile: OnFile;
  onPictures(message: string): Promise<Record<string, string>>;
  onKey(e: KeyboardEvent): void;
};

export function Conversation({ thread, dark, heldUp, problem, onRetry, back, onBack, onNext, onArchive, onLater, onLabels, onStar, starred, tags, later, onFile, onPictures, onKey }: Props) {
  const { messages } = thread;
  const last = messages.length - 1;
  const hasText = (m: Message) => thread.whole || m.html !== null || m.text !== null;
  // Only what was chosen here. The rest follows from the messages, because more of them can still arrive. What can be
  // read from the start stays open when they do.
  const [chosen, setChosen] = useState<Record<string, boolean>>(() => (last >= 0 && hasText(messages[last]) ? { [messages[last].id]: true } : {}));
  const isOpen = (m: Message, i: number) => chosen[m.id] ?? i === last;
  const [unfolded, setUnfolded] = useState(false);
  // With three or more older messages the middle ones fold into one line.
  const folded = unfolded || last < 3 ? [] : messages.filter((m, i) => i > 0 && i < last && !(m.id in chosen));

  return (
    <div className="thread">
      <div className="bar">
        <button className="quiet" onClick={onBack}>{back} <span className="key">{{ Today: 'T', Inbox: 'I', Search: 'Esc' }[back]}</span></button>
        <button className="quiet" onClick={onNext}>Next <span className="key">J</span></button>
        {onArchive && <button className="quiet" onClick={onArchive}>Archive <span className="key">E</span></button>}
        <button className="quiet" aria-haspopup="dialog" data-menu="later" onClick={onLater}>{later ? backOn(later) : 'Later'} <span className="key">H</span></button>
        <button className="quiet" onClick={onStar}>{starred ? 'Remove star' : 'Star'} <span className="key">S</span></button>
        <button className="quiet" aria-haspopup="dialog" data-menu="labels" onClick={onLabels}>Label <span className="key">L</span></button>
      </div>
      <h1>{thread.subject}</h1>
      {(starred || tags.length > 0) && <p className="tags">{[...(starred ? ['Starred'] : []), ...tags].map((t) => <span key={t} className="cut tag">{t}</span>)}</p>}
      {messages.map((m, i) => {
        if (folded.includes(m)) {
          return m === folded[0] ? (
            <button key="fold" className="folded" onClick={() => setUnfolded(true)}>
              {folded.length} earlier {folded.length === 1 ? 'message' : 'messages'}
            </button>
          ) : null;
        }
        const flip = () => setChosen((c) => ({ ...c, [m.id]: !isOpen(m, i) }));
        const name = m.mine ? 'You' : m.fromName;
        return isOpen(m, i) ? (
          <article key={m.id} className="card message">
            <button className="who" aria-expanded="true" onClick={flip}>
              <span><b>{name}</b>{m.fromEmail !== name && <span className="address">{m.fromEmail}</span>}</span>
              <span className="time" title={longDate(m.date)}>{shortDate(m.date)}</span>
            </button>
            {(m.to || m.cc) && <p className="to">{m.to && `To ${m.to}`}{m.to && m.cc && '. '}{m.cc && `Cc ${m.cc}`}</p>}
            {hasText(m) ? (
              <MessageBody message={m} dark={dark} onPictures={onPictures} onKey={onKey} />
            ) : (
              <>
                <p className="first">{m.snippet}</p>
                <p className="blocked" role="status">
                  {problem ?? (heldUp ? 'Google limits how much Ada can fetch per minute. The rest comes by itself.' : 'Getting the rest')}
                  {problem && <button className="quiet" onClick={onRetry}>Try again</button>}
                </p>
              </>
            )}
            {hasText(m) && m.files.length > 0 && <Files message={m.id} files={m.files} onFile={onFile} />}
          </article>
        ) : (
          <button key={m.id} className="closed" aria-expanded="false" onClick={flip}>
            <b className="cut">{m.mine ? 'You' : m.fromName.split(' ')[0]}</b>
            <span className="cut">{m.snippet}</span>
            <span className="time">{shortDate(m.date)}</span>
          </button>
        );
      })}
    </div>
  );
}
