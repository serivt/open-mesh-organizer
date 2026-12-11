// Typed wrappers over Tauri commands, events and the omo:// protocol.

import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { ask, open } from '@tauri-apps/plugin-dialog';
import type { FolderNode, ModelPage, ModelQuery, Progress, Root } from './types';

export const listRoots = () => invoke<Root[]>('list_roots');
export const addRoot = (path: string) => invoke<Root>('add_root', { path });
export const removeRoot = (id: number) => invoke<void>('remove_root', { id });
export const folderTree = (rootId: number) => invoke<FolderNode>('folder_tree', { rootId });
export const queryModels = (query: ModelQuery) => invoke<ModelPage>('query_models', { query });
export const rescan = () => invoke<void>('rescan');

export async function pickFolder(): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false });
  return typeof picked === 'string' ? picked : null;
}

/** Native yes/no dialog; `window.confirm` is not available in the webview. */
export const confirmAction = (message: string, title: string) =>
  ask(message, { title, kind: 'warning', okLabel: 'Remove', cancelLabel: 'Cancel' });

export const onProgress = (cb: (p: Progress) => void): Promise<UnlistenFn> =>
  listen<Progress>('scan:progress', (e) => cb(e.payload));

export const onModelsChanged = (cb: () => void): Promise<UnlistenFn> =>
  listen('models:changed', () => cb());

// Custom protocols are served as http://<scheme>.localhost on Windows.
const PROTOCOL_BASE = navigator.userAgent.includes('Windows')
  ? 'http://omo.localhost/'
  : 'omo://localhost/';

export const thumbUrl = (hash: string) => `${PROTOCOL_BASE}thumb/${hash}`;
export const meshUrl = (id: number) => `${PROTOCOL_BASE}mesh/${id}`;
