const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();

/** "09:12" today, "Tue" this week, "14 Dec" this year, "14 Dec 2025" before that. */
export function shortDate(ms: number, now = new Date()): string {
  const d = new Date(ms);
  const age = Math.round((day(now) - day(d)) / 86_400_000);
  if (age === 0) return clock(ms);
  if (age > 0 && age < 7) return d.toLocaleDateString('en-GB', { weekday: 'short' });
  return d.toLocaleDateString('en-GB', {
    day: 'numeric',
    month: 'short',
    ...(d.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' }),
  });
}

export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
}

export function longDate(ms: number): string {
  const d = new Date(ms).toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' });
  return `${d}, ${clock(ms)}`;
}
