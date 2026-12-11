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

export interface ModelQuery {
  rootId?: number | null;
  dir?: string | null;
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
}

export interface ModelPage {
  total: number;
  items: ModelSummary[];
}

export interface Progress {
  done: number;
  total: number;
}

/** What the grid shows: everything, a root, or a folder inside a root. */
export interface Selection {
  rootId: number | null;
  dir: string | null;
}
