# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.8.0] - 2026-12-28

### Added

- Orient action (beta): rates every way to lay the model for resin printing (supports needed, islands, suction cups, flat area towards the plate, height). A sphere around the model shows each side green to red as it would do facing the plate, and a click lays that side down; the model is painted with what needs supports, its islands and its suction cups; the best three ways are listed to apply. The file is not changed.
- Locks for the scale and the rotation, in the panel and as buttons on the scene under a shorter layer slider; a locked rotation hides the rings.
- Thickness action: measures the wall under every part of the surface and paints walls too thin to print in red (the limit is editable, 0.8 mm by default), with the share of the surface that is too thin.
- Ruler on the scene (M): click two points of the model for the distance between them and along each axis, and the wall under each once measured.
- Undo and redo of the viewer's changes (scale, rotation, hollowing, filled cavities, holes, repair shown, cuts), on the scene or with ⌘Z / Shift+⌘Z.
- Cut mode in the Segment action, like Blender's CatPin: draw a line across the model to cut it with a plane (only what lies inside its disc), move or tilt it or leave it out, and give each cut a round or square pin with its socket, or magnet holes (one or two, at the widest spot or where you click), with a clearance for resin or FDM and an optional gap. The pieces show apart and save in one file or one file each, grouped in the library. Find parts can hand its borders over as cuts.
- The ruler can draw a circle of a set radius, placed with a click and moved with arrows, to see whether figures fit in an area; it shows the diameter and the area.
- X, Y and Z buttons on the scene look straight along each axis in a flat (2D) view, as in Blender, from the other side on a second click; a 2D/3D button switches perspective off and on.

### Changed

- The parts of a group sit in a bar at the foot of the viewer, like the actions on top, instead of a column on the right; guide images keep the column.

### Fixed

- Cavities of a model saved hollow by the app show again in the layer preview instead of looking solid.
- Segment at creases no longer misses a sharp inner fold depending on how the model lies against the grid (it also failed the Windows tests of 0.7.0).

## [0.7.0] - 2026-12-19

### Added

- Layer preview in the viewer: a slider on the scene cuts the model at any layer, with an editable layer height.
- Hollowing preview (inner mode): set the wall thickness and apply; the layer preview sweeps down and up through the walls and the panel shows the resin saved. The file is not changed.
- Cavities of a hollowing listed with their volumes and, in the Hollow action, shown in color through a see-through model.
- Fill Cavity action: tick cavities of a hollowing (the others dim in the viewer) and fill them back to solid.
- Segment action: split a model into parts where its thickness changes (limbs, tail…), with an adjustable sensitivity, or at the creases of the surface (like a flame on a tail), optionally with one clean border per contact between parts. Tick or point at parts to bring them out, merge the ticked ones into one, or paint parts by hand with a brush of adjustable size.
- Repair action: Check looks for what slicers warn about (separate shells, shells inside or crossing others, holes, non-manifold edges, flipped, degenerate and duplicated triangles), shows them on the model and finds each shell when pointed at; Repair shows the model fixed (inner shells and specks removed, triangles turned, holes closed) next to the original. The file is not changed.
- Drill Holes action: click a hollowed model to drill drain holes of a set diameter straight in from the surface, with the cavities seen through the model; the panel tells which cavity each hole drains and which have none. The model can be turned there too. Apply cuts the holes through the model on screen. Find pools paints where liquid would stay in the cavities with the model turned as it is (green runs dry, yellow to magenta pools deeper) or, in Best spots, how much liquid a hole at each point would let out (red drains the most); it lists each pool with its volume and drills at its bottom on request. The file is not changed.
- Save in the viewer: after confirming, writes the model with the changes made (repaired, hollowed, holes cut, scaled, turned) over the file or as a copy where you pick, the folder of the original by default. STL, 3MF or OBJ; colors and textures are not kept. Notes of what was done go beside it in a `.omt` file, so a model hollowed and saved by the app opens with its cavities ready to fill or drill.
- Floating Model, Repair, Hollow, Fill Cavity, Drill Holes and Segment actions over the viewer pick what the side panel shows.
- Split in the Segment action: turn the parts into separate objects with their cuts closed (too-bent cuts moved onto a plane), glide them apart and back together, one at a time if wanted. The file is not changed.
- Rotation in the Model action: angles per axis in the panel, or drag the rings on the model; it rests on the bed again. The file is not changed.
- Resizable viewer side panel with the current layer and a scale preview: size in mm or ratio in %, per axis or locked together. The file is not changed.

## [0.6.0] - 2026-12-11

### Added

- Guide images for single models, not only groups.
- Blender files (`.blend`, 2.63 to 5.x): every visible mesh object, without modifiers.

## [0.5.0] - 2026-12-11

### Added

- Models inside `.rar` archives (RAR 5) are indexed and viewed without extracting them.

## [0.4.0] - 2026-12-11

### Added

- Models inside `.zip` and `.7z` archives are indexed and viewed without extracting them.

### Fixed

- Identical files indexed at the same time could end up without a thumbnail.

## [0.3.0] - 2026-12-11

### Added

- ChiTuBox project files (`.ctp`): viewer with supports (`S` hides them), sizes, and
  ChiTuBox's own preview as the thumbnail.
- Favorites: star models (`F`) and list them from the sidebar.
- Collapse an added folder to hide its subfolders in the sidebar.
- Open with: open models in a program you pick, such as a slicer; it is remembered.
- Duplicates: identical files are marked and listed together with the space they waste.

## [0.2.0] - 2026-12-11

### Added

- Sort the grid by name, size or date modified.
- OBJ support: thumbnails, viewer, search and format filter.
- Groups for models that belong together: a match shows the whole group, together.
- Group suggestions from shared name stems, and grouping a whole folder.
- Stack groups into one card; step through parts or show them all in the viewer.
- Parts panel in the viewer with a thumbnail of each part.
- Guide images per group, picked by the user and shown in the viewer.
- Tag all parts of a group at once.

### Changed

- The tag list scrolls on its own and has a search box, so long lists no longer scroll the whole sidebar.
- Model names are shown without the file extension; the format badge already tells it.

## [0.1.0] - 2026-12-11

### Added

- Gallery of STL and 3MF files from the folders you choose, kept up to date as files change.
- Thumbnails rendered locally, or taken from the 3MF when it has one.
- 3D viewer with size in millimetres; opens with Space or double-click.
- Tags: create, rename, delete, and tag several models at once.
- Tag every model in a folder from the sidebar.
- Right-click menu on models: open, open in default app, show in Finder/Explorer, copy path, tags, rename, move to trash.
- Right-click menu on folders: tag all, show in Finder/Explorer, rescan, remove.
- Search by name, folder and tag.
- Filter by format (STL, 3MF) from the sidebar.
- File size on each model and total size per folder.
- Tags follow files moved or renamed outside the app.
- Windows installer and portable `.exe` attached to each GitHub release.

[unreleased]: https://github.com/serivt/open-mesh-organizer/compare/v0.8.0...HEAD
[0.8.0]: https://github.com/serivt/open-mesh-organizer/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/serivt/open-mesh-organizer/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/serivt/open-mesh-organizer/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/serivt/open-mesh-organizer/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/serivt/open-mesh-organizer/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/serivt/open-mesh-organizer/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/serivt/open-mesh-organizer/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/serivt/open-mesh-organizer/releases/tag/v0.1.0
