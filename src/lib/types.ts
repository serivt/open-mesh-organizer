// Mirrors of the Rust types in crates/core/src/db/mod.rs (serialized camelCase).

export interface Root {
  id: number;
  path: string;
}

export interface FolderNode {
  name: string;
  /** Relative to the root, '' for the root itself. */
  path: string;
  /** Files in this folder and all its subfolders. */
  count: number;
  children: FolderNode[];
}

export interface ModelQuery extends Filter {
  offset: number;
  limit: number;
}

export interface ModelSummary {
  id: number;
  rootId: number;
  name: string;
  relPath: string;
  format: 'stl' | '3mf';
  size: number;
  hash: string | null;
  status: 'pending' | 'ok' | 'error';
  error: string | null;
  triangles: number | null;
  /** Bounding box size in millimetres. */
  dims: [number, number, number] | null;
  hasThumb: boolean;
  tagIds: number[];
}

/** Anything whose tags can be edited: a model, or each model in a folder. */
export interface TagTarget {
  id: number;
  tagIds: number[];
}

/** An open tag editor: what it edits and how to describe it. */
export interface TagEdit {
  targets: TagTarget[];
  label: string;
}

export interface Tag {
  id: number;
  name: string;
  /** Models currently on disk that carry the tag. */
  count: number;
}

export interface ModelPage {
  total: number;
  items: ModelSummary[];
}

export interface Progress {
  done: number;
  total: number;
}

/** Which folder the grid shows: everything, a root, or a folder inside a root. */
export interface Selection {
  rootId: number | null;
  dir: string | null;
}

/** Everything that narrows the grid. */
export interface Filter extends Selection {
  /** Words matched against name, folder and tags; all must match. */
  text: string;
  /** Models must carry every one of these tags. */
  tagIds: number[];
}
