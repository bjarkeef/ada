type Mood = 'calm' | 'thinking' | 'happy';

export function AdaFace({ size, mood = 'calm' }: { size: number; mood?: Mood }) {
  return <span className="ada" data-mood={mood} aria-hidden="true" style={{ '--s': `${size}px` } as React.CSSProperties} />;
}
