# Open Mesh Organizer

A lightweight, local organizer and viewer for STL and 3MF files for 3D printing.

- **Your files stay where they are.** Point it at folders; nothing is imported, copied or moved.
- **No account, no cloud, no telemetry.** The only thing it writes is its own index and
  thumbnail cache.
- **Fast.** Thumbnails are rendered on the CPU in parallel, in the background, and
  multi-hundred-megabyte resin models are fine. The grid handles thousands of models.

> Status: early development. Folder scanning, the thumbnail grid and the 3D viewer work.
> Tags and search are next.

## Features

- Recursive scanning of chosen folders, kept up to date by a file watcher. Only changed
  files are reprocessed.
- STL (binary and ASCII) and 3MF, including multi-part 3MF from Bambu Studio and
  OrcaSlicer and their embedded thumbnails.
- 3D viewer (Space or double-click): rotate, zoom, pan, size in millimetres.
  Large models load with a progress bar.
- Keyboard navigation in the grid with the arrow keys.
- Tags survive files being moved or renamed outside the app (matched by content hash).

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

The index (`index.sqlite`) and thumbnails (`thumbs/`) are in the app data directory:

| Platform | Path |
| --- | --- |
| macOS | `~/Library/Application Support/io.github.serivt.open-mesh-organizer` |
| Linux | `~/.local/share/io.github.serivt.open-mesh-organizer` |
| Windows | `%APPDATA%\io.github.serivt.open-mesh-organizer` |

Deleting that folder resets the app; your model files are never touched.

## License

[MIT](LICENSE)
