# Open Mesh Organizer

Lightweight, local, open-source organizer and viewer for STL, 3MF, OBJ, ChiTuBox project (`.ctp`)
and Blender (`.blend`) files.
It should open instantly and do a few things well.

## Principles (non-negotiable)

- Never import, copy or move user files into the app. Only read the folders the user
  points at. The only exceptions, always explicit user actions: renaming a model in
  place (never replacing another file), moving models to the system trash (after
  confirmation, never a permanent delete) and saving the viewer's changes (Save, after
  confirmation: over the model, or as a copy where the user picks in the system's
  save dialog; written next to it and moved into place, with the notes of what was
  done beside it in `<model>.omt`, which follow the model when it is renamed or
  trashed; or, with cuts, the pieces: in one file picked in that dialog, or one new
  file per piece in a folder the user picks, never over another file). They live in
  `crates/core/src/files.rs`, `trash_models`, `save_model` and `save_parts`; nothing
  else may change user files.
- No accounts, no cloud, no telemetry. Everything is local.
- Apart from those actions, the app writes only its own SQLite index (`index.sqlite`),
  the thumbnail cache (`thumbs/`), copies of the guide images the user picks for
  groups and models (`images/`, named by content hash) and copies of models taken out of archives
  to open them in another program (`extracted/`, emptied at startup), all in the app
  data directory
  (macOS: `~/Library/Application Support/io.github.serivt.open-mesh-organizer`).
- One screen: folders and tags on the left, grid in the center, search on top.
  The viewer opens with Space or double-click.
- Minimal dependencies. Justify every new crate or npm package (in the PR/commit).
- Must stay portable to Linux and Windows even though development happens on macOS.

## Scope

v1: thumbnail gallery of chosen folders, fast 3D viewer (rotate, zoom, size in mm),
tags and search. Out of scope: slicing, mesh editing, print data, other formats
(STEP, .lys, .chitubox zip projects, sliced files such as .ctb). Archives: `.zip`, `.7z`
and `.rar` (RAR 5 only, own decoder; no RAR 4, encryption or multi-volume archives).

Milestones: 1) scan + grid + thumbnails, 2) 3D viewer with dimensions,
3) tags and search. All three are done; v1 polish and packaging come next.

## Stack and layout

- `crates/core` (`omo-core`): all logic, no Tauri dependency, so tests build fast.
  - `mesh/` STL (binary + ASCII, own parser) and 3MF (zip + streaming XML, Production
    extension components, units), OBJ (positions and faces only, Y-up turned Z-up) and
    ChiTuBox `.ctp` projects (undocumented binary; layout notes in `mesh/ctp.rs`;
    supports are built as cylinders and sent as a second block after the model) and
    Blender `.blend` files (read through the file's own struct catalogue, gzip or
    zstd; mesh objects placed by their transforms, no modifiers; notes on the
    layouts per version in `mesh/blend.rs`, test files in `tests/data/blend`).
    Everything is reduced to triangles in millimetres.
  - `mesh/wire.rs` binary format the viewer receives (32-byte header + f32 positions).
  - `voxel.rs` voxel grid shared by the previews below: band-limited distances to the
    triangles and the outside found by flooding from the border (winding-independent).
  - `hollow.rs` hollowing preview ("inner" mode): on the voxel grid, inner wall
    traced with marching tetrahedra, split into its separate closed cavities (each
    traps resin). Served as `hollow/{id}/{wall}/{sx}/{sy}/{sz}`, volumes and cavities
    in `x-*` headers; view only, never written to a file.
  - `segment.rs` segmentation preview (Segment action): local thickness of the inside
    (largest inscribed ball, from an exact distance transform), parts grown from the
    thickest points while alike to their part's peak (`sensitivity`), small parts
    merged; each triangle takes the part the inside points around it vote for,
    Gaussian-weighted so borders are smooth, then a majority filter clears specks. With
    `creases` it cuts at concave folds of the surface instead: triangles turned outward
    from the grid, bend per edge, basins flooded from the least bent and merged while
    the mean bend along their border is under the folded share set by the sensitivity.
    With `clean` (`clean_borders`), each part is one piece of surface (islands go to the
    neighbour sharing most edges; separate shells keep their part) and two parts that
    touch in more than one place or pinch at a corner merge, until stable.
    In every mode, parts under 0.5% of the volume finally join the part they share
    most edges with, or the nearest one (`absorb_tiny`, e.g. an eye shell in a head).
    Served as `segment/{id}/{sensitivity}/{thickness|creases}/{loose|clean}` (one `u16` per triangle,
    parts in `x-parts`); view only, never written to a file. Parts painted by hand
    get their volumes from `part_volumes`, served as `segment-volumes/{id}` (POST, the
    labels in the body as `text/plain` so the page sends no preflight).
  - `split.rs` caps for the split preview: each part's border is traced into closed
    loops (pinches paired around the corner's fan), laid on their best-fit plane and
    filled with a constrained Delaunay triangulation (`spade`, the loop edges as
    constraints, odd-loop triangles kept so rings keep their hole); a loop along
    several neighbours may fold, one stretch per neighbour. A loop still too bent is
    moved onto its plane: the section loop that matches it becomes the border
    (triangles crossing it split, those between change part, corners near the plane
    only nudged for their side); what no plane takes gets a least-area cap. Only
    borders that end open (holes in the model) stay open. Served as `split/{id}`
    (POST labels; the relabelled triangles when moved, then caps and pieces per
    part; `x-open`, `x-moved`, `x-curved`); view only, never written to a file.
  - `cut.rs` cuts for printing in pieces (Cut mode of the Segment action): a plane
    and a disc on it cut the loops of the section that lie whole inside the disc
    (triangles split along the plane, the surface apart at those loops; a face that
    leaves both sides joined is not cut; shells it does not reach stay with the
    piece they lie in). Faces closed by a constrained Delaunay triangulation with a
    connector's outline: a pin (round or square, chamfered) on one side and a socket
    widened by the clearance on the other, or a magnet hole on both, at the pole of
    inaccessibility of the face or where the user put it, one or a pair as far apart
    as it allows, made smaller or left out without room; a gap trims
    both sides back. `export::parts` cuts the model with the viewer's changes, served
    as `cut/{id}` (POST, the plan as JSON; pieces in the file's coordinates;
    `x-cuts`, `x-volumes`, `x-holes`) and saved by `save_parts`, whose pieces in
    separate files are grouped once indexed (`Indexer::group_when_indexed`).
  - `repair.rs` model check (Repair action), what slicers warn about: shells (pieces
    joined by shared edges) and whether each lies inside or crosses a closed one
    (rays straight up from 64 probe points, parity), holes (runs of open edges),
    non-manifold edges, triangles flipped against most of their shell (facing
    carried across shared edges), inside-out shells, degenerate and duplicated
    triangles. Served as `repair/{id}` (shell and flags per triangle, problem edges
    as lines; `x-shells`, `x-edges`, `x-counts`). `fix` repairs a copy: bad
    triangles dropped, flipped ones turned, flaps trimmed, holes closed with
    `split::fill_minimal`, then shells inside others and specks removed; served as
    `repair-fix/{id}` (a wire mesh; `x-fixed`, `x-after`). View only, never written
    to a file.
  - `export.rs` the viewer's changes made for real, for Save: repaired, hollowed
    (cavity walls tidied: corners within 1 µm merged, slivers dropped, gaps patched),
    drain holes cut (triangles inside each cylinder removed, the two loops left
    joined by angle around the axis), scaled, turned and rested on the bed; writers
    for binary STL, OBJ (Y up) and 3MF (stored zip). `save_model` in the shell writes
    over the model (not in archives, not `.ctp`/`.blend`) or where the save dialog says.
    Cavity walls are written last, a run per cavity.
  - `sidecar.rs` the `.omt` notes Save writes beside a model (plain text: the model's
    BLAKE3 hash, wall thickness, each cavity's volume and run of triangles, holes), so
    the app knows the cavities it made instead of guessing from shells. Served as
    `cavities/{id}` (`x-cavities`, `x-wall`); the viewer shows them as the hollowing,
    for Fill Cavity and Drill Holes, until another is applied.
  - `orient.rs` how printing in resin would go with each side of a model facing the
    plate (Orient action): overhangs needing supports, islands (minima of height
    standing out by more than a grid cell, from a union-find sweep up the heights),
    suction cups (liquid held with gravity turned away from the plate, minimax flood
    per piece), flat area towards the plate and height; on the model clustered into a
    128-cell grid. `survey` rates 512 directions (`orient/{id}/{sx}/{sy}/{sz}`, 8 `f32`
    each), `map` one and marks each triangle (`orient-map/...`, a byte each).
  - `thickness.rs` the wall under each triangle (Thickness action): rays from its
    middle into the model (the side a ray leaves through an odd number of crossings,
    so winding does not matter), the median of a narrow cone of them, over a bounding
    volume hierarchy. Served as `thickness/{id}/{sx}/{sy}/{sz}` (an `f32` per
    triangle, NaN where no wall was found).
  - `render/` CPU rasterizer for thumbnails (orthographic, z-buffer, flat shading, SSAA).
  - `thumbs.rs` PNG cache keyed by BLAKE3 content hash, versioned by `RENDERER_VERSION`.
  - `images.rs` guide images of groups (`group_images`) and models (`file_images`):
    imported (copied) by content hash, swept when unused.
  - `archive.rs` models inside `.zip`, `.7z` and `.rar` archives: listed from the
    archive's directory and read in place, never extracted to disk for indexing or
    viewing. In a solid 7z or RAR, reading an entry decompresses everything before it
    in its block or run. `archive/rar.rs` is our own RAR 5 reader, ported from
    libarchive's clean-room decoder (never from the UnRAR source, whose license
    forbids it); its test archives come from libarchive (`tests/data/rar`).
  - `db/` SQLite schema (`schema.sql`), migrations via `user_version`, queries.
  - `scan/` walk + diff (path, size, mtime), per-file processing, `indexer.rs`
    (coordinator thread, rayon pool with a memory budget, file watcher).
- `src-tauri`: thin Tauri 2 shell: commands, events, the `omo://` protocol.
- `src`: Svelte 5 + TypeScript + Vite frontend (no SvelteKit).
  - `src/viewer/` three.js scene (Z up, flat shading without normals, render on demand)
    and the binary mesh loader. The viewer component is imported lazily so three.js
    never slows down startup. The layer preview (`LayerSlider.svelte`, on the scene)
    only clips the model at a height and fills the section through stencil parity,
    which does not depend on winding; it is not slicing. Floating actions on the scene
    (`ViewerTools.svelte`: Model, Repair, Thickness, Hollow, Fill Cavity, Drill Holes, Segment (with its Cut mode: `setCuts`, `setKnife` for a line drawn across the model, `section.ts` for the section shown live, `setSplitPieces`, and `borderCuts.ts` turning the borders between parts into cuts),
    Orient, and Save, which opens `SaveDialog.svelte`) pick what `ViewerPanel.svelte`
    shows (locks for the scale and the turn sit in its headings and in
    `QuickTools.svelte` under the layer slider, with undo and redo of the viewer's
    changes and the ruler, `setMeasure`, which also draws a circle of a set radius to move around, `setMeasureCircle`, and views straight along each axis, `viewAlong`, flat through a very narrow field of view, `setFlat`; a locked turn hides the rings): the scale, turn and hollowing previews (`ModelScene.setScale`,
    `setRotation` with three's `TransformControls` rings in the Model, Drill Holes and
    Orient actions, resting
    the turned model on the bed from every vertex; `setHollow`,
    `setFilled` drops a filled cavity's run of triangles; `setDrill` drills drain holes
    on a click (normal from the triangles around the depth-picked point, raycast to
    the first cavity wall) and `setHoles` shows them as cylinders, in the frontend only, or cut (Apply: the
    model's and the cavity walls' shaders discard what lies inside each hole, up to
    `MAX_CUT_HOLES`, and an open tube lines it); `computePooling`
    paints where liquid would stay in the cavities as turned now (`pooling.ts`: minimax
    flood over the welded cavity walls from the holes, heights up the scene; the impact of a hole
    at each corner, the liquid above it in its pool from prefix sums of the wall's
    signed area seen from above; `holeTo` drills to the bottom of a pool from the
    nearest surface point); segment parts are painted
    with `setSegments`, brought out with `setSegmentHighlight`, merged in the view
    only with `setSegmentMerges` and painted by hand with `setBrush` (surface found
    from one pixel of depth, triangles from `triangleGrid.ts`), and shown apart with
    `setSplit` (one indexed mesh per part over the shared positions, gliding out from
    the centre and back together as separate objects; `setSplitSolo`, `setSplitCaps`); view only: the file is never changed), the Repair check painted with `setRepair` and
    `setRepairHighlight` (shell brought out, the rest see-through) and the repaired
    copy shown in the file's place with `setRepaired`, the Orient action's sphere
    around the model (`setOrientSphere`, colored by rank of `orient.ts`'s scores, its
    far half only; a click lays that side down, `turnFacingDown`) and map on it
    (`setOrientMap`), the thickness map (`setThicknessMap`), the layer and the
    viewer settings (`src/lib/viewerSettings.ts`).

## Design rules worth knowing

- Rows in `files` are identified by path. A vanished file becomes `status = 3` (missing)
  instead of being deleted; when content with the same hash shows up elsewhere, the
  old row is reused so its tags and favorite mark survive moves done outside the app.
  Edits keep the row because the path stays the same.
- Only the indexer thread writes during indexing; commands use a separate connection
  (WAL mode).
- Binary data never goes through JSON: thumbnails (`thumb/{hash}`), meshes
  (`mesh/{file id}`, `hollow/...`, `segment/...`) and guide images (`image/{name}`) are served by the
  `omo://localhost/...` protocol (`http://omo.localhost/...` on Windows).
- Files are read with `fs::read`, not mmap: a file truncated while mapped would crash
  the app with SIGBUS. Binary STL is rendered straight from the read buffer.
- A root that cannot be read (unplugged drive) is skipped, never treated as empty.
- Search uses the FTS5 `search` table (trigram tokenizer, rowid = `files.id`, columns
  name, dir, tags). Words of 3+ characters go through FTS, shorter ones fall back to
  `LIKE`. Any change to a file's name, folder or tags must call `index_search`.
- Tag colors are derived from the tag id in the frontend (`src/lib/tags.ts`), not stored.
- Groups (`db/groups.rs`, table `model_groups`, `files.group_id`): a model is in at most
  one group. In `query_models`, folder, format, group and duplicates narrow what can be
  shown; text, tags and favorites select matches, and a match brings in the rest of its
  group (within the narrowed set). The duplicates view orders copies together. Each
  group is placed where its best-placed match sorts, with its other parts right after.
  A group is shown only while two or more parts are on disk; trashed parts keep their
  group, and explicit removals dissolve a group left with one part.
- An archive is indexed as a folder: a model inside has the index path
  `pack.zip/inner/model.stl` and `files.entry = 'inner/model.stl'`. Its size is the
  uncompressed size and its mtime the archive's, so any change to the archive rechecks
  every model in it. `Db::file_location` returns a `Location` (archive path + entry);
  read models through `Location::read`, never `fs::read` on the path. Models inside
  archives cannot be renamed or trashed (`editable_path` refuses); opening them in
  another program extracts a copy (`openable_path`).
- Schema changes are new numbered files in `db/` added to `MIGRATIONS`; `schema.sql`
  (version 1) never changes.
- Renames and trashing update the row right away (`file_renamed`, `file_trashed`) instead
  of waiting for the watcher. A trashed file stays as a missing row, so restoring it
  brings its tags back.
- Opening and revealing files use `tauri-plugin-opener`'s Rust functions only; the
  plugin is not registered, so the frontend cannot open arbitrary paths. Commands take
  file ids and resolve paths from the index. "Open with" programs (`db/apps.rs`, table
  `apps`) are picked by the native dialog from Rust (`add_app`) and referred to by id,
  so the page can never choose what gets run.

## Commands

```sh
npm install                          # once
npm run tauri dev                    # run the app (Vite + Tauri, hot reload)
npm run tauri build                  # release bundle
cargo test -p omo-core               # unit tests (parsers, rasterizer, db, indexer)
cargo clippy --workspace --all-targets
cargo fmt --all
npm run check                        # svelte-check / TypeScript
cargo run -p omo-core --release --example thumbnail -- model.stl out.png
```

## CI and releases

`.github/workflows/release.yml` runs only when a GitHub release is published. It runs
`svelte-check`, the frontend build, `cargo fmt --check` (Linux), `clippy -D warnings` and
all tests on Windows and Linux, then builds Windows and attaches the NSIS installer and
the portable `.exe` to the release. Nothing runs on push or pull request, so run the
checks locally before committing. Keep tests platform-neutral: no hard-coded `/` paths
in assertions on `Path`s built from strings, and no cleanup that fails while a file is
still open (Windows cannot delete open files).

To release: bump the version in `Cargo.toml`, `package.json` and
`src-tauri/tauri.conf.json`, move the `[Unreleased]` entries in `CHANGELOG.md` under the
new version, then publish a release tagged `vX.Y.Z` (the workflow fails if the tag does
not match `tauri.conf.json`).

## Conventions

- Talk to the user in Spanish; code, comments, commits and docs in English.
- Commits follow the repo's commit skill (`.claude/skills/commit/SKILL.md`, invoked as
  `/commit` in Claude Code): `<emoji> <Imperative description>`, atomic, no co-author
  lines. Never push unless asked.
- User-visible changes get a one-line entry under `[Unreleased]` in `CHANGELOG.md`
  ([Keep a Changelog](https://keepachangelog.com/en/1.1.0/)). Keep entries short.
- Tauri plugin calls need a permission in `src-tauri/capabilities/default.json`;
  `window.confirm`/`alert` go through the dialog plugin, so use its `ask()` instead.
- TypeScript is pinned to 6.x because svelte-check does not support 7 yet.
- Rust is pinned in `rust-toolchain.toml` so local builds and CI see the same lints;
  bump it deliberately and fix new clippy warnings in the same change.
