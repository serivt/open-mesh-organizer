# Open Mesh Organizer

A lightweight, local organizer and viewer for STL, 3MF, OBJ, ChiTuBox project (`.ctp`) and Blender (`.blend`) files for 3D printing.

- **Your files stay where they are.** Point it at folders; nothing is imported, copied or moved.
  Files only change when you rename one or move it to the trash from the app.
- **No account, no cloud, no telemetry.** Besides those changes you ask for, the only
  thing it writes is its own index and thumbnail cache.
- **Fast.** Thumbnails are rendered on the CPU in parallel, in the background, and
  multi-hundred-megabyte resin models are fine. The grid handles thousands of models.

> Status: early development. Everything planned for v1 works: folder scanning,
> thumbnail grid, 3D viewer, tags and search.

## Features

- Recursive scanning of chosen folders, kept up to date by a file watcher. Only changed
  files are reprocessed.
- STL (binary and ASCII) and 3MF, including multi-part 3MF from Bambu Studio and
  OrcaSlicer and their embedded thumbnails, OBJ (Y-up, turned Z-up like slicers do),
  ChiTuBox projects (`.ctp`: the models as oriented on the plate, with ChiTuBox's
  own preview, supports included, as the thumbnail) and Blender files (`.blend`, 2.63
  to 5.x: every visible mesh object in place, without modifiers; one Blender unit is
  one millimetre, as in Blender's STL export).
- Models inside `.zip`, `.7z` and `.rar` (RAR 5) archives, read in place without
  extracting: the archive shows up as a folder. They can be tagged, viewed and opened in
  other apps, but not renamed or trashed. Encrypted and multi-volume archives are not
  read.
- 3D viewer (Space or double-click): rotate, zoom, pan, size in millimetres.
  Large models load with a progress bar. ChiTuBox projects show their supports, which
  the Supports checkbox (or `S`) hides.
- Search by name, folder or tag (`/` or Cmd/Ctrl+F); typing part of a word is enough.
- Tags: select models (Cmd/Ctrl-click for several) and press `T`, or use the `#` button
  next to a folder to tag everything in it, subfolders included. Click tags in the
  sidebar to filter; several tags narrow the results.
- Favorites: press `F`, click the star on a card or right-click a model. Favorites in the
  sidebar shows them all; it combines with tags, formats and search.
- Duplicates: identical files in different places are marked `×2`, `×3`… Duplicates in the
  sidebar lists them with their folders, largest first, and how much space the extra
  copies take.
- Right-click a model to open it, open it in its default app or in a program you choose
  (your slicers are remembered for next time), show it in Finder/Explorer, copy its path,
  edit tags, rename it (`F2`) or move it to the trash (`Delete`, or Cmd+Backspace on
  macOS). Right-click a folder to tag everything in it, show it, rescan it or remove it
  from the library.
- Filter by format (STL, 3MF, OBJ, CTP or BLEND) from the sidebar; it combines with folders, tags and
  search.
- File size on every model and the total size of each folder in the sidebar.
- Collapse an added folder (the arrow, or double-click it) to hide its subfolders.
- Sort by name, size or date modified (above the grid); the choice is remembered.
- Groups for models that belong together, such as the parts of one print: select them
  and press Cmd/Ctrl+G, group a whole folder, or let the app suggest groups from shared
  name stems (`dragon_head`, `dragon_wing`). When one part matches a search or a tag,
  the whole group shows up, together. Stack each group into one card, step through
  the parts in the viewer with the arrow keys or the thumbnail panel, or show all parts
  together (`A`).
- Guide images (photos or renders to follow when assembling or painting) for a group or
  a single model; the app keeps its own copies, so the originals can move or go.
- Keyboard navigation in the grid with the arrow keys.
- Tags survive files being moved or renamed outside the app (matched by content hash),
  and come back when a file is restored from the trash.

## Building

Requirements: Rust (stable), Node.js 20+, and the
[Tauri prerequisites](https://tauri.app/start/prerequisites/) for your platform.

```sh
npm install
npm run tauri dev      # development
npm run tauri build    # release bundle
cargo test -p omo-core # tests
```

## Where data lives

The index (`index.sqlite`), thumbnails (`thumbs/`), guide images (`images/`) and
copies of models taken out of archives to open them in another app (`extracted/`, emptied
at startup) are in the app data directory:

| Platform | Path |
| --- | --- |
| macOS | `~/Library/Application Support/io.github.serivt.open-mesh-organizer` |
| Linux | `~/.local/share/io.github.serivt.open-mesh-organizer` |
| Windows | `%APPDATA%\io.github.serivt.open-mesh-organizer` |

Deleting that folder resets the app; your model files are never touched.

## Windows builds

Each [GitHub release](https://github.com/serivt/open-mesh-organizer/releases) has a
Windows installer (`*_x64-setup.exe`) and a portable `.exe` (`*_x64-portable.exe`) that
runs without installing (it uses the WebView2 runtime included in Windows 10 and 11).
Builds are not code-signed yet, so SmartScreen will warn the first time.

## License

[MIT](LICENSE)
