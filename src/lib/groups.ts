// Group colors and naming helpers.

/** A hue spread by the golden angle so neighbouring ids look different. */
export const groupColor = (id: number) => `hsl(${Math.round((id * 137.508) % 360)} 60% 52%)`;

/** Colors for the parts shown together in the viewer. */
export const partColor = (index: number) => `hsl(${Math.round((index * 137.508 + 210) % 360)} 45% 62%)`;

const SEPARATORS = /[_\-\s.([]+$/;

/**
 * A name for a new group: the start the names share (`dragon_head`, `dragon_wing`
 * → "dragon"), else the folder they are in.
 */
export function suggestGroupName(names: string[], folder: string): string {
  const stems = names.map((n) => n.replace(/\.[^.]+$/, ''));
  let prefix = stems[0] ?? '';
  for (const s of stems.slice(1)) {
    let i = 0;
    while (i < prefix.length && i < s.length && prefix[i].toLowerCase() === s[i].toLowerCase()) i++;
    prefix = prefix.slice(0, i);
  }
  prefix = prefix.replace(SEPARATORS, '');
  if (names.length > 1 && prefix.length >= 3) return prefix;
  return folder || stems[0] || 'Group';
}
