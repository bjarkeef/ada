import { useState } from 'react';
import { AdaFace } from './Ada';

const HILLS = (
  <g>
    <circle className="rise" cx="590" cy="150" r="46" fill="#f4e9e4" />
    <path d="M0 214 C140 150 260 170 400 206 S660 236 828 160 V300 H0Z" fill="#6d5f8d" />
    <path d="M0 252 C180 196 330 226 500 250 S740 250 828 222 V300 H0Z" fill="#3f3a63" />
  </g>
);
const SEA = (
  <g>
    <circle className="rise" cx="250" cy="176" r="54" fill="#fbdcd3" />
    <rect x="0" y="190" width="828" height="110" fill="#1f5a72" />
    <rect x="196" y="206" width="108" height="4" rx="2" fill="#fbdcd3" />
    <rect x="216" y="224" width="68" height="4" rx="2" fill="#fbdcd3" />
    <rect x="234" y="242" width="32" height="4" rx="2" fill="#fbdcd3" />
    <path className="rise" d="M600 190 L600 122 L654 178 Z" fill="#e8f1f4" />
    <path d="M572 192 H668 L650 210 H590 Z" fill="#12394a" />
  </g>
);
const NIGHT = (
  <g>
    {[[120, 60], [240, 110], [390, 48], [520, 96], [742, 70]].map(([x, y]) => <circle key={x} cx={x} cy={y} r="2" fill="#dfe7f2" />)}
    <path className="rise" d="M640 52 A44 44 0 1 0 682 118 A36 36 0 1 1 640 52Z" fill="#dfe7f2" />
    <path d="M0 236 L90 190 L170 232 L270 168 L380 238 L480 200 L590 246 L700 186 L828 240 V300 H0Z" fill="#22384a" />
    <path d="M0 268 C200 240 420 276 828 254 V300 H0Z" fill="#16262f" />
  </g>
);
const SCENES = [{ sky: '#b99bb4', art: HILLS }, { sky: '#8fc0cf', art: SEA }, { sky: '#0f1b26', art: NIGHT }];

export function Done({ cleared }: { cleared: number }) {
  const [at, setAt] = useState(() => Math.floor(Math.random() * SCENES.length));
  const { sky, art } = SCENES[at];
  return (
    <section className="done" aria-label="Inbox is clear">
      <button className="scene" aria-label="Show another picture" onClick={() => setAt((at + 1) % SCENES.length)} style={{ background: sky }}>
        <svg viewBox="0 0 828 300" preserveAspectRatio="xMidYMax slice" aria-hidden="true">{art}</svg>
      </button>
      <div className="line">
        <AdaFace size={64} mood="happy" />
        <div>
          <h1>Your inbox is clear</h1>
          <p>{cleared ? `${cleared} archived since you opened Ada.` : 'Nothing is waiting for you.'}</p>
        </div>
      </div>
    </section>
  );
}
