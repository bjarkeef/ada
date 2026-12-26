import { useEffect, useRef, useState } from 'react';
import type { Label } from './backend';
import { choices, dayName, readDay } from './later';

/** Where a menu opens: under the line or the button it belongs to. */
export type Anchor = { top: number; bottom: number; right: number } | null;

type Item = { id: string; name: string; hint?: string; checked?: boolean; run(): void };
type Props = {
  name: string;
  placeholder: string;
  typed: string;
  onType(text: string): void;
  items: Item[];
  note: string;
  anchor: Anchor;
  onClose(): void;
};

const WIDTH = 360;
const HEIGHT = 340;

function Menu({ name, placeholder, typed, onType, items, note, anchor, onClose }: Props) {
  const box = useRef<HTMLDialogElement>(null);
  const [at, setAt] = useState(0);
  const current = Math.min(at, items.length - 1);
  useEffect(() => box.current?.showModal(), []);
  useEffect(() => {
    box.current?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' });
  }, [current]);
  const below = anchor && anchor.bottom + HEIGHT < window.innerHeight;
  const place = anchor
    ? {
        left: Math.max(16, anchor.right - WIDTH),
        ...(below ? { top: anchor.bottom + 4 } : { bottom: Math.max(16, window.innerHeight - anchor.top + 4) }),
      }
    : { left: `calc(50vw - ${WIDTH / 2}px)`, top: '20vh' };
  return (
    <dialog
      ref={box}
      className="menu"
      aria-label={name}
      style={place}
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
          aria-label={placeholder}
          aria-expanded="true"
          aria-controls="choices"
          aria-activedescendant={items[current] ? `choice-${current}` : undefined}
          placeholder={placeholder}
          value={typed}
          spellCheck={false}
          autoComplete="off"
          onChange={(e) => {
            setAt(0);
            onType(e.target.value);
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === 'ArrowDown') setAt(Math.min(items.length - 1, current + 1));
            else if (e.key === 'ArrowUp') setAt(Math.max(0, current - 1));
            else if (e.key === 'Enter') !e.repeat && items[current]?.run();
            else if (e.key !== 'Tab') return;
            e.preventDefault();
          }}
        />
        <div id="choices" role="listbox" aria-label={name}>
          {items.map((item, i) => (
            <div
              key={item.id}
              id={`choice-${i}`}
              role="option"
              aria-selected={i === current}
              aria-checked={item.checked}
              className="result"
              onMouseMove={(e) => (e.movementX || e.movementY) && setAt(i)}
              onClick={item.run}
            >
              <span className="cut">{item.name}</span>
              <span className="time">{item.checked === undefined ? item.hint : item.checked ? 'On' : ''}</span>
            </div>
          ))}
        </div>
        <p className="note" role="status">{note}</p>
      </div>
    </dialog>
  );
}

type LaterProps = { sender: string; anchor: Anchor; onPick(at: number): void; onBack?: () => void; onClose(): void };

export function LaterMenu({ sender, anchor, onPick, onBack, onClose }: LaterProps) {
  const [typed, setTyped] = useState('');
  const read = readDay(typed);
  const items: Item[] = typed.trim()
    ? read ? [{ id: 'typed', name: dayName(read), run: () => onPick(read) }] : []
    : [
        ...(onBack ? [{ id: 'back', name: 'Bring back now', run: onBack }] : []),
        ...choices().map((c) => ({ id: c.name, name: c.name, hint: dayName(c.at), run: () => onPick(c.at) })),
      ];
  return (
    <Menu
      name="Bring this back"
      placeholder="Type a day, such as friday or 8 january"
      typed={typed}
      onType={setTyped}
      items={items}
      note={typed.trim() && !read ? 'Try friday, 8 january, in two weeks or tomorrow 14:30.' : `If ${sender} writes first, it comes back then. Ada has to be open.`}
      anchor={anchor}
      onClose={onClose}
    />
  );
}

type LabelProps = { labels: Label[]; on: string[]; anchor: Anchor; onFlip(label: Label, on: boolean): void; onMake(name: string): void; onClose(): void };

export function LabelMenu({ labels, on, anchor, onFlip, onMake, onClose }: LabelProps) {
  const [typed, setTyped] = useState('');
  const words = typed.trim();
  const same = (l: Label) => l.name.toLowerCase() === words.toLowerCase();
  const items: Item[] = labels
    .filter((l) => l.name.toLowerCase().includes(words.toLowerCase()))
    .sort((a, b) => Number(same(b)) - Number(same(a)))
    .map((l) => ({ id: l.id, name: l.name, checked: on.includes(l.id), run: () => onFlip(l, !on.includes(l.id)) }));
  if (words && !labels.some(same)) {
    items.push({
      id: 'new',
      name: `Make the label “${words}”`,
      run: () => {
        setTyped('');
        onMake(words);
      },
    });
  }
  return (
    <Menu
      name="Labels"
      placeholder="Find or make a label"
      typed={typed}
      onType={setTyped}
      items={items}
      note="These are your Gmail labels."
      anchor={anchor}
      onClose={onClose}
    />
  );
}
