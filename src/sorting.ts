import type { AdaState, Row } from './backend';

/** What Ada's kinds of mail are called. Colour tells them apart, and the words say the same. */
const NEEDS: Record<string, { name: string; color: string }> = {
  reply: { name: 'Reply', color: 'var(--signal)' },
  lead: { name: 'New lead', color: 'var(--new)' },
  overdue: { name: 'Overdue', color: 'var(--alert)' },
  task: { name: 'To do', color: 'var(--quote)' },
  unclear: { name: 'Not sorted', color: 'var(--quiet)' },
  // Moved here by the person.
  mine: { name: '', color: 'var(--quiet)' },
};

const GROUPS = [['receipt', 'Receipts'], ['newsletter', 'Newsletters'], ['notice', 'Notices'], ['other', 'Other']] as const;

/** Why this computer sorts nothing, though sorting is on. Empty when it does. */
export function heldBack(ada: AdaState): string {
  if (ada.notSorted) return ada.notSorted;
  if (ada.local ? ada.localModel : ada.hasKey) return '';
  return `${ada.local ? 'No model is picked on this computer. Pick one' : 'This computer has no Claude key. Add one'} in Settings, or let your other computer sort.`;
}

export type Group = { kind: string; name: string; rows: Row[] };

export const status = (row: Row) => NEEDS[row.sorted?.kind ?? ''];
export const needsYou = (row: Row) => !!status(row);

/** The rest of what Ada sorted, without the empty groups. */
export const groups = (rows: Row[]): Group[] =>
  GROUPS.map(([kind, name]) => ({ kind, name, rows: rows.filter((r) => r.sorted?.kind === kind) })).filter((g) => g.rows.length);
