// Number formatting shared by the grid and the sidebar.

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB'];

/**
 * Bytes in the largest unit that keeps the number under 1000: 30 MB, 3 GB.
 * Decimal units (1 MB = 1000 KB), as Finder and most file managers show them.
 */
export function formatBytes(bytes: number): string {
  let n = bytes;
  let unit = 0;
  while (Math.round(n) >= 1000 && unit < UNITS.length - 1) {
    n /= 1000;
    unit++;
  }
  const text = unit > 0 && n < 10 ? n.toFixed(1).replace(/\.0$/, '') : Math.round(n).toString();
  return `${text} ${UNITS[unit]}`;
}

/** A model's file name without its extension; the format is shown apart. */
export const displayName = (fileName: string) => fileName.replace(/\.(stl|3mf|obj|ctp|blend)$/i, '');
