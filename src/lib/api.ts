// Typed wrappers over Tauri commands, events and the omo:// protocol.

import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { ask, open } from '@tauri-apps/plugin-dialog';
import { isWindows } from './platform';
import type { App, CutPlan, DuplicateStats, FolderNode, FormatCount, Group, GroupSuggestion, ModelPage, ModelQuery, Progress, Root, SavedModel, SavedParts, SaveEdits, SegmentSettings, Tag, TagTarget } from './types';

export const listRoots = () => invoke<Root[]>('list_roots');
export const addRoot = (path: string) => invoke<Root>('add_root', { path });
export const removeRoot = (id: number) => invoke<void>('remove_root', { id });
export const folderTree = (rootId: number) => invoke<FolderNode>('folder_tree', { rootId });
export const queryModels = (query: ModelQuery) => invoke<ModelPage>('query_models', { query });
export const rescan = () => invoke<void>('rescan');
export const rescanRoot = (rootId: number) => invoke<void>('rescan_root', { rootId });

/** Opens a model with the program the system associates with it. */
export const openModel = (id: number) => invoke<void>('open_model', { id });
/** Programs saved to open models with. */
export const listApps = () => invoke<App[]>('list_apps');
/** Shows the system picker and saves the chosen program; null if cancelled. */
export const addApp = () => invoke<App | null>('add_app');
export const removeApp = (id: number) => invoke<void>('remove_app', { id });
export const openWith = (appId: number, ids: number[]) => invoke<void>('open_with', { appId, ids });
export const revealModel = (id: number) => invoke<void>('reveal_model', { id });
export const revealFolder = (rootId: number, dir: string) => invoke<void>('reveal_folder', { rootId, dir });
export const renameModel = (id: number, name: string) => invoke<void>('rename_model', { id, name });
/**
 * Saves a model with the viewer's changes: over it, or as a copy picked in the save
 * dialog (null when cancelled).
 */
export const saveModel = (id: number, edits: SaveEdits, copy: boolean) =>
  invoke<SavedModel | null>('save_model', { id, edits, copy });
export const saveParts = (id: number, plan: CutPlan, together: boolean, format: 'stl' | '3mf' | 'obj') =>
  invoke<SavedParts | null>('save_parts', { id, plan, together, format });
/** Moves models to the system trash; returns how many were moved. */
export const trashModels = (ids: number[]) => invoke<number>('trash_models', { ids });

export const formatCounts = () => invoke<FormatCount[]>('format_counts');

export const listTags = () => invoke<Tag[]>('list_tags');
/** Every model in a folder, subfolders included ('' for the whole root). */
export const folderTagTargets = (rootId: number, dir: string) =>
  invoke<TagTarget[]>('folder_tag_targets', { rootId, dir });
export const createTag = (name: string) => invoke<Tag>('create_tag', { name });
export const renameTag = (id: number, name: string) => invoke<void>('rename_tag', { id, name });
export const deleteTag = (id: number) => invoke<void>('delete_tag', { id });
export const setTags = (fileIds: number[], add: number[], remove: number[]) =>
  invoke<void>('set_tags', { fileIds, add, remove });

export const setFavorite = (fileIds: number[], favorite: boolean) =>
  invoke<void>('set_favorite', { fileIds, favorite });
/** Identical copies on disk and the space the extras take. */
export const duplicateStats = () => invoke<DuplicateStats>('duplicate_stats');
/** Favorite models currently on disk. */
export const favoriteCount = () => invoke<number>('favorite_count');

export const listGroups = () => invoke<Group[]>('list_groups');
export const createGroup = (name: string, fileIds: number[]) => invoke<Group>('create_group', { name, fileIds });
export const addToGroup = (groupId: number, fileIds: number[]) =>
  invoke<void>('add_to_group', { groupId, fileIds });
export const removeFromGroup = (fileIds: number[]) => invoke<void>('remove_from_group', { fileIds });
export const renameGroup = (id: number, name: string) => invoke<void>('rename_group', { id, name });
export const deleteGroup = (id: number) => invoke<void>('delete_group', { id });
/** Ungrouped models under a folder whose names share a stem. */
export const groupSuggestions = (rootId: number, dir: string) =>
  invoke<GroupSuggestion[]>('group_suggestions', { rootId, dir });
/** Every part of these groups with its tags. */
export const groupTagTargets = (groupIds: number[]) => invoke<TagTarget[]>('group_tag_targets', { groupIds });
/** Copies the pictures into the app's data and adds them to the group's guide images. */
export const addGroupImages = (groupId: number, paths: string[]) =>
  invoke<string[]>('add_group_images', { groupId, paths });
/** Removes one guide image, or all of them without `name`. */
export const removeGroupImage = (groupId: number, name?: string) =>
  invoke<void>('remove_group_image', { groupId, name: name ?? null });
/** Copies the pictures into the app's data and adds them to the model's own guide images. */
export const addModelImages = (id: number, paths: string[]) => invoke<string[]>('add_model_images', { id, paths });
/** Removes one of the model's own guide images, or all of them without `name`. */
export const removeModelImage = (id: number, name?: string) =>
  invoke<void>('remove_model_image', { id, name: name ?? null });
/** All parts of a group on disk, by name. */
export const groupParts = async (groupId: number) =>
  (await queryModels({ groupId, offset: 0, limit: 1000 })).items;

export async function pickFolder(): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false });
  return typeof picked === 'string' ? picked : null;
}

export async function pickImages(defaultPath?: string): Promise<string[]> {
  const picked = await open({
    multiple: true,
    defaultPath,
    filters: [{ name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp', 'gif'] }],
  });
  return Array.isArray(picked) ? picked : typeof picked === 'string' ? [picked] : [];
}

/** Native yes/no dialog; `window.confirm` is not available in the webview. */
export const confirmAction = (message: string, title: string, okLabel = 'Remove') =>
  ask(message, { title, kind: 'warning', okLabel, cancelLabel: 'Cancel' });

export const onProgress = (cb: (p: Progress) => void): Promise<UnlistenFn> =>
  listen<Progress>('scan:progress', (e) => cb(e.payload));

export const onModelsChanged = (cb: () => void): Promise<UnlistenFn> =>
  listen('models:changed', () => cb());

// Custom protocols are served as http://<scheme>.localhost on Windows.
const PROTOCOL_BASE = isWindows ? 'http://omo.localhost/' : 'omo://localhost/';

export const thumbUrl = (hash: string) => `${PROTOCOL_BASE}thumb/${hash}`;
export const meshUrl = (id: number) => `${PROTOCOL_BASE}mesh/${id}`;
/** Inner wall of the model hollowed with `wall` mm walls at `scale`; volumes in headers. */
export const hollowUrl = (id: number, wall: number, scale: number[]) =>
  `${PROTOCOL_BASE}hollow/${id}/${wall}/${scale.join('/')}`;
/** Part of each triangle of the model split with `sensitivity` (0 to 1), by thickness or at its folds; parts in a header. */
/** POST the part of each triangle (little-endian `u16`s) to get the parts' volumes as `v0,v1,...` mm³. */
export const segmentVolumesUrl = (id: number) => `${PROTOCOL_BASE}segment-volumes/${id}`;
/** POST the part of each triangle to get the caps closing the cuts between parts (binary; open cuts in `x-open`). */
export const splitUrl = (id: number) => `${PROTOCOL_BASE}split/${id}`;
export const cutUrl = (id: number) => `${PROTOCOL_BASE}cut/${id}`;
export const repairUrl = (id: number) => `${PROTOCOL_BASE}repair/${id}`;
export const cavitiesUrl = (id: number) => `${PROTOCOL_BASE}cavities/${id}`;
export const orientUrl = (id: number, [sx, sy, sz]: number[]) => `${PROTOCOL_BASE}orient/${id}/${sx}/${sy}/${sz}`;
export const orientMapUrl = (id: number, [sx, sy, sz]: number[], [dx, dy, dz]: number[]) =>
  `${PROTOCOL_BASE}orient-map/${id}/${sx}/${sy}/${sz}/${dx}/${dy}/${dz}`;
export const thicknessUrl = (id: number, [sx, sy, sz]: number[]) =>
  `${PROTOCOL_BASE}thickness/${id}/${sx}/${sy}/${sz}`;
export const repairFixUrl = (id: number) => `${PROTOCOL_BASE}repair-fix/${id}`;
export const segmentUrl = (id: number, { sensitivity, creases, clean }: SegmentSettings) =>
  `${PROTOCOL_BASE}segment/${id}/${sensitivity}/${creases ? 'creases' : 'thickness'}/${clean ? 'clean' : 'loose'}`;
export const imageUrl = (name: string) => `${PROTOCOL_BASE}image/${name}`;

/** Copies text; falls back to the legacy API where the async one is unavailable. */
export async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const area = document.createElement('textarea');
    area.value = text;
    document.body.appendChild(area);
    area.select();
    document.execCommand('copy');
    area.remove();
  }
}
