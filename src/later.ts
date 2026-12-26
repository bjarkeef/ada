import { clock } from './dates';

const DAYS = ['sunday', 'monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday'];
const MONTHS = ['january', 'february', 'march', 'april', 'may', 'june', 'july', 'august', 'september', 'october', 'november', 'december'];
const NUMBERS: Record<string, number> = { a: 1, one: 1, two: 2, three: 3, four: 4, five: 5, six: 6 };
/** Mail comes back at the start of the working day, unless you say when. */
const MORNING = 8;
const EVENING = 18;

function day(now: Date, days: number, hour = MORNING, minute = 0): Date {
  return new Date(now.getFullYear(), now.getMonth(), now.getDate() + days, hour, minute);
}

/** Days until the next such weekday, never today. */
const until = (now: Date, weekday: number) => (weekday - now.getDay() + 7) % 7 || 7;

export type Choice = { name: string; at: number };

/** What the Later menu offers before you type. */
export function choices(now = new Date()): Choice[] {
  const list: Choice[] = [];
  if (now.getHours() < EVENING - 2) list.push({ name: 'This evening', at: +day(now, 0, EVENING) });
  list.push({ name: 'Tomorrow morning', at: +day(now, 1) });
  const monday = until(now, 1);
  if (monday > 1) list.push({ name: 'Monday', at: +day(now, monday) });
  list.push({ name: 'In two weeks', at: +day(now, 14) });
  return list;
}

/** Reads a day, such as "friday", "in two weeks" or "8 january 14:30". Null for anything else and for the past. */
export function readDay(typed: string, now = new Date()): number | null {
  let text = typed.trim().toLowerCase().replace(/\s+/g, ' ');
  let [hour, minute] = [MORNING, 0];
  const time = text.match(/(?:^| )(?:at )?(\d{1,2})[:.](\d{2})$/);
  if (time) {
    [hour, minute] = [+time[1], +time[2]];
    if (hour > 23 || minute > 59) return null;
    text = text.slice(0, time.index).trim();
  }
  const found = date(text, now, !!time);
  if (!found) return null;
  found.setHours(hour, minute);
  return +found > +now ? +found : null;
}

function date(text: string, now: Date, timed: boolean): Date | null {
  if (timed && (!text || text === 'today')) return day(now, 0);
  if (text === 'tomorrow') return day(now, 1);
  if (text === 'next week') return day(now, until(now, 1));
  let m = text.match(/^(?:in )?(\d{1,3}|[a-z]+) (day|week|month)s?$/);
  if (m) {
    const n = NUMBERS[m[1]] ?? +m[1];
    if (!(n > 0)) return null;
    if (m[2] !== 'month') return day(now, m[2] === 'week' ? n * 7 : n);
    // The last day of a shorter month, not the start of the one after.
    const last = new Date(now.getFullYear(), now.getMonth() + n + 1, 0).getDate();
    return new Date(now.getFullYear(), now.getMonth() + n, Math.min(now.getDate(), last));
  }
  m = text.match(/^(?:on |next )?([a-z]{3,})$/);
  if (m) {
    const i = DAYS.findIndex((d) => d.startsWith(m![1]));
    return i < 0 ? null : day(now, until(now, i));
  }
  m = text.match(/^(\d{1,2})\.? ([a-z]{3,})$/);
  if (m) {
    const [d, month] = [+m[1], MONTHS.findIndex((x) => x.startsWith(m![2]))];
    if (month < 0) return null;
    let found = new Date(now.getFullYear(), month, d);
    if (+found <= +day(now, 0, 0)) found = new Date(now.getFullYear() + 1, month, d);
    return found.getDate() === d ? found : null;
  }
  return null;
}

/** "Monday 4 January", with the time when it is not the usual morning. */
export function dayName(at: number, now = new Date()): string {
  const d = new Date(at);
  const name = d.toLocaleDateString('en-GB', {
    weekday: 'long',
    day: 'numeric',
    month: 'long',
    ...(d.getFullYear() - now.getFullYear() > 1 ? { year: 'numeric' } : {}),
  }).replace(',', '');
  return d.getHours() === MORNING && !d.getMinutes() ? name : `${name}, ${clock(at)}`;
}

/** The same, short enough for a line in the list. */
export function backOn(at: number, now = new Date()): string {
  const d = new Date(at);
  if (d.toDateString() === now.toDateString()) return `Back ${clock(at)}`;
  return `Back ${d.toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short' }).replace(',', '')}`;
}
