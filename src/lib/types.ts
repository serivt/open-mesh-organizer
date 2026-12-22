// Mirrors of the Rust types in crates/core/src/db/mod.rs (serialized camelCase).

/** A program the user picked to open models with, such as a slicer. */
export interface App {
  id: number;
  name: string;
  path: string;
}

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
  /** Total size in bytes of those files. */
  size: number;
  /** An archive shown as a folder. */
  archive: boolean;
  children: FolderNode[];
}

export interface ModelQuery extends Partial<Filter> {
  /** Only the parts of this group. */
  groupId?: number;
  /** Groups shown in full while groups are collapsed. */
  expanded?: number[];
  offset: number;
  limit: number;
}

export type ModelFormat = 'stl' | '3mf' | 'obj' | 'ctp' | 'blend';

export interface FormatCount {
  format: ModelFormat;
  /** Models currently on disk in this format. */
  count: number;
}

export interface ModelSummary {
  id: number;
  rootId: number;
  name: string;
  relPath: string;
  format: ModelFormat;
  size: number;
  hash: string | null;
  status: 'pending' | 'ok' | 'error';
  error: string | null;
  triangles: number | null;
  /** Bounding box size in millimetres. */
  dims: [number, number, number] | null;
  hasThumb: boolean;
  tagIds: number[];
  favorite: boolean;
  /** Files on disk with this exact content, this one included. */
  copies: number;
  /** Index path of the archive the model is in; it cannot be renamed or trashed. */
  archive: string | null;
  /** False for a part shown only because another part of its group matched. */
  matched: boolean;
  /** Set when the model is in a group with at least two parts on disk. */
  group: GroupInfo | null;
  /** Stored names of the model's own guide images, served by `imageUrl`. */
  images: string[];
}

export interface GroupInfo {
  id: number;
  name: string;
  /** 1-based position among the group's parts, by name. */
  index: number;
  /** Parts on disk. */
  size: number;
  /** Parts in the current result; a collapsed group stands for all of them. */
  inView: number;
  /** Stored names of the group's guide images, served by `imageUrl`. */
  images: string[];
}

/** Models that belong together, such as the parts of one print. */
export interface Group {
  id: number;
  name: string;
  /** Parts on disk. */
  count: number;
}

/** Models that look like parts of one thing, offered for grouping. */
export interface GroupSuggestion {
  name: string;
  dir: string;
  fileIds: number[];
  names: string[];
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
  /** Offered when the models have group parts that are not included yet. */
  expand?: { label: string; run: () => void };
}

/** An open group editor: which models and a name to start from. */
export interface GroupEdit {
  fileIds: number[];
  label: string;
  suggested: string;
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
  /** Only favorites, from every folder. */
  favorites?: boolean;
  /** Only models with identical copies, copies together and largest first. */
  duplicates?: boolean;
}

export interface DuplicateStats {
  /** Models whose content is on disk more than once, every copy counted. */
  count: number;
  /** Bytes taken by all copies but one of each. */
  wasted: number;
}

export type SortKey = 'name' | 'size' | 'modified';

/** Everything that narrows or orders the grid. */
export interface Filter extends Selection {
  /** Words matched against name, folder and tags; all must match. */
  text: string;
  /** Models must carry every one of these tags. */
  tagIds: number[];
  /** Models may have any of these formats; empty means all. */
  formats: ModelFormat[];
  /** `modified` is the modification time on disk. */
  sort: SortKey;
  descending: boolean;
  /** Show each group as one stacked card. */
  collapseGroups: boolean;
}

/** A context menu entry, or a divider. */
export type MenuItem =
  | { label: string; hint?: string; danger?: boolean; disabled?: boolean; run: () => void }
  | 'separator';

/** An open context menu at a point on screen. */
export interface Menu {
  x: number;
  y: number;
  items: MenuItem[];
}

/** What can be done to models from the grid. */
export interface ModelActions {
  open: (model: ModelSummary) => void;
  openExternal: (model: ModelSummary) => void;
  openWith: (app: App, models: ModelSummary[]) => void;
  /** Pick an app with the system picker, save it and open the models in it. */
  openWithOther: (models: ModelSummary[]) => void;
  manageApps: () => void;
  reveal: (model: ModelSummary) => void;
  copyPath: (models: ModelSummary[]) => void;
  tag: (models: ModelSummary[]) => void;
  /** Make a new group of the models, or add them to an existing one. */
  group: (models: ModelSummary[]) => void;
  removeFromGroup: (models: ModelSummary[]) => void;
  setFavorite: (models: ModelSummary[], favorite: boolean) => void;
  renameGroup: (group: GroupInfo) => void;
  dissolveGroup: (group: GroupInfo) => void;
  /** Pick pictures for the group, starting in the folder of `near`. */
  addGroupImages: (group: GroupInfo, near: ModelSummary) => Promise<void>;
  /** Remove one guide image, or all of them without `name`. */
  removeGroupImage: (group: GroupInfo, name?: string) => Promise<void>;
  /** Pick pictures for the model itself; resolves to the stored names added. */
  addModelImages: (model: ModelSummary) => Promise<string[]>;
  /** Remove one of the model's own guide images, or all of them without `name`. */
  removeModelImage: (model: ModelSummary, name?: string) => Promise<void>;
  rename: (model: ModelSummary) => void;
  /** Resolves true if the models were moved to the trash. */
  trash: (models: ModelSummary[]) => Promise<boolean>;
}

/** Volumes of a hollowing preview, in mm³. */
export interface HollowResult {
  /** The solid model. */
  volume: number;
  /** All the cavities. */
  cavity: number;
  /** Separate closed cavities, largest first, with their triangles in the inner wall. */
  cavities: { volume: number; triangles: number }[];
}

/** How a segmentation preview splits: `sensitivity` from 0 to 1, by thickness or at the surface's folds, with clean borders or not. */
export interface SegmentSettings {
  sensitivity: number;
  creases: boolean;
  /** Every part one piece and every two parts meeting along a single border. */
  clean: boolean;
}

/** Parts of a segmentation preview, largest first, in mm³ at the file's size. */
/** One shell of the Repair action's check: a piece of surface joined by shared edges. */
export interface RepairShell {
  triangles: number;
  /** mm³, at the file's size; only meaningful when closed. */
  volume: number;
  /** Edges only one triangle uses: holes. */
  openEdges: number;
  /** Inside another closed shell, crossing one, or facing inwards. */
  inside: boolean;
  crossing: boolean;
  inverted: boolean;
}

export interface RepairResult {
  /** Largest first; a model in dust lists only its largest. */
  shells: RepairShell[];
  shellCount: number;
  holes: number;
  openEdges: number;
  nonManifold: number;
  flipped: number;
  degenerate: number;
  duplicate: number;
}

/** The viewer's changes to save, in the file's coordinates. */
export interface SaveEdits {
  /** Cavities the model already had (from its notes), and whether each was filled. */
  cavities: { volume: number; start: number; count: number; filled: boolean }[];
  /** Start from the model as the Repair action repaired it. */
  repaired: boolean;
  hollow: { wall: number; filled: number[] } | null;
  holes: { at: [number, number, number]; dir: [number, number, number]; length: number; diameter: number }[];
  scale: [number, number, number];
  /** Degrees about X, Y and Z, in that order. */
  rotation: [number, number, number];
}

/** What goes on the faces of a cut: a pin and its socket, or a hole on both for a magnet. */
export type ConnectorShape = 'none' | 'round' | 'square' | 'magnet';
/** The piece that gets the pin: the smaller, or the one the plane's normal points to (front) or away from. */
export type PinSide = 'smaller' | 'front' | 'back';

export interface Connector {
  shape: ConnectorShape;
  /** Width of the pin or the magnet, mm. */
  diameter: number;
  /** How far the pin goes into the other piece, or how thick the magnet is, mm. */
  length: number;
  side: PinSide;
  /** Two on each face, as far apart as it allows, so the pieces cannot turn. */
  pair: boolean;
  /** Where on the face (file's coordinates, onto the plane), or null for its widest spot. */
  at: [number, number, number] | null;
}

/**
 * A cut of the Cut mode: a plane in the file's coordinates, cutting only the loops
 * of its section within `radius` mm of `origin`.
 */
export interface PlaneCut {
  id: number;
  origin: [number, number, number];
  normal: [number, number, number];
  radius: number;
  connector: Connector;
  /** Kept in the list but left out of the cutting. */
  off?: boolean;
}

/** How the pieces fit: room around a pin in its socket and material taken off between the faces, mm. */
export interface CutFit {
  clearance: number;
  gap: number;
}

/** What `cut/{id}` is sent: the changes to cut and the cuts. */
export interface CutPlan {
  edits: SaveEdits;
  cuts: Omit<PlaneCut, 'id' | 'off'>[];
  fit: CutFit;
}

/** What a cut did: faces made, connectors made, made smaller to fit and left out. */
export interface CutOutcome {
  faces: number;
  connectors: number;
  shrunk: number;
  skipped: number;
}

export interface SavedParts {
  names: string[];
  folder: string;
  failedHoles: number;
}

export interface SavedModel {
  name: string;
  /** Holes that could not be cut and were left out. */
  failedHoles: number;
}

/** The model repaired for the view: what was done and what is left. */
export interface RepairFix {
  fixed: { shells: number; triangles: number; flipped: number; holes: number };
  left: {
    shells: number;
    holes: number;
    nonManifold: number;
    flipped: number;
    degenerate: number;
    duplicate: number;
  };
}

export interface SegmentResult {
  parts: { volume: number; triangles: number }[];
}
