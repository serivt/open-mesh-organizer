// Wording and shortcuts that differ between operating systems.

const ua = navigator.userAgent;
export const isWindows = ua.includes('Windows');
export const isMac = !isWindows && ua.includes('Mac');

export const revealLabel = isMac ? 'Show in Finder' : isWindows ? 'Show in Explorer' : 'Show in folder';
export const trashName = isWindows ? 'Recycle Bin' : 'Trash';
/** Finder uses Cmd+Backspace; elsewhere it is the Delete key. */
export const trashHint = isMac ? '⌘⌫' : 'Del';

/** Label of the Cmd (macOS) or Ctrl key in shortcut hints. */
export const modKey = isMac ? '⌘' : 'Ctrl+';

export const isTrashKey = (e: KeyboardEvent) =>
  e.key === 'Delete' || (isMac && e.key === 'Backspace' && e.metaKey);

/** Absolute path of a model, in the platform's own form. */
export function absolutePath(rootPath: string, relPath: string): string {
  const sep = rootPath.includes('\\') ? '\\' : '/';
  return rootPath.replace(/[\\/]+$/, '') + sep + relPath.split('/').join(sep);
}
