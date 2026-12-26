import { expect, test } from 'vitest';
import { choices, dayName, readDay } from './later';

// A Saturday.
const now = new Date(2026, 11, 26, 14, 0);
const read = (typed: string) => {
  const at = readDay(typed, now);
  return at && dayName(at, now);
};

test('reads the days people type', () => {
  expect(read('tomorrow')).toBe('Sunday 27 December');
  expect(read('  In TWO weeks ')).toBe('Saturday 9 January');
  expect(read('3 days')).toBe('Tuesday 29 December');
  expect(read('fri')).toBe('Friday 1 January');
  expect(read('saturday')).toBe('Saturday 2 January');
  expect(read('next week')).toBe('Monday 28 December');
  expect(read('8 jan')).toBe('Friday 8 January');
  expect(read('8. january 14:30')).toBe('Friday 8 January, 14:30');
  expect(read('17:00')).toBe('Saturday 26 December, 17:00');
  expect(read('2 months')).toBe('Friday 26 February');
  expect(dayName(readDay('1 month', new Date(2026, 0, 31))!)).toContain('28 February');
});

test('refuses what it does not understand, and the past', () => {
  for (const typed of ['', 'soon', '31 february', '0 days', '13:00', 'today', '25:00', 'monday 9:99', 'x weeks']) expect(read(typed), typed).toBeNull();
});

test('only offers times that are still to come', () => {
  expect(choices(now).map((c) => c.name)).toEqual(['This evening', 'Tomorrow morning', 'Monday', 'In two weeks']);
  const sunday = new Date(2026, 11, 27, 22, 0);
  expect(choices(sunday).map((c) => c.name)).toEqual(['Tomorrow morning', 'In two weeks']);
  for (const c of choices(sunday)) expect(c.at).toBeGreaterThan(+sunday);
});
