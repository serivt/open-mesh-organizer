// Viewer settings, remembered on this machine; storage may be unavailable.

export interface ViewerSettings {
  /** Layer height of the layer preview, in mm. */
  layerHeight: number;
  /** Width of the side panel, in px. */
  panelWidth: number;
  /** Wall thickness of the hollowing preview, in mm. */
  hollowWall: number;
  /** Sensitivity of the segmentation preview, in %: more cuts the higher. */
  segmentSensitivity: number;
  /** Segment at the surface's concave folds instead of by thickness. */
  segmentCreases: boolean;
  /** Segment with one border per contact between two parts. */
  segmentClean: boolean;
  /** Radius of the brush that paints segment parts, in mm. */
  brushSize: number;
  /** Diameter of the drain holes drilled, in mm. */
  drillDiameter: number;
  /** Walls thinner than this are marked too thin to print, in mm. */
  minWall: number;
}

const KEY = 'omo.viewer';

export const LAYER_HEIGHT = { min: 0.01, max: 1 };
export const PANEL_WIDTH = { min: 200, max: 480, default: 240 };
export const HOLLOW_WALL = { min: 0.5, max: 10 };
export const SEGMENT_SENSITIVITY = { min: 0, max: 100 };
export const BRUSH_SIZE = { min: 0.5, max: 30 };
export const DRILL_DIAMETER = { min: 0.5, max: 10 };
export const MIN_WALL = { min: 0.1, max: 10 };

const DEFAULTS: ViewerSettings = {
  layerHeight: 0.05,
  panelWidth: PANEL_WIDTH.default,
  hollowWall: 2,
  segmentSensitivity: 50,
  segmentCreases: false,
  segmentClean: false,
  brushSize: 3,
  drillDiameter: 2,
  minWall: 0.8,
};

export function loadViewerSettings(): ViewerSettings {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    return {
      layerHeight: within(saved?.layerHeight, LAYER_HEIGHT) ?? DEFAULTS.layerHeight,
      panelWidth: within(saved?.panelWidth, PANEL_WIDTH) ?? DEFAULTS.panelWidth,
      hollowWall: within(saved?.hollowWall, HOLLOW_WALL) ?? DEFAULTS.hollowWall,
      segmentSensitivity: within(saved?.segmentSensitivity, SEGMENT_SENSITIVITY) ?? DEFAULTS.segmentSensitivity,
      segmentCreases: saved?.segmentCreases === true,
      segmentClean: saved?.segmentClean === true,
      brushSize: within(saved?.brushSize, BRUSH_SIZE) ?? DEFAULTS.brushSize,
      drillDiameter: within(saved?.drillDiameter, DRILL_DIAMETER) ?? DEFAULTS.drillDiameter,
      minWall: within(saved?.minWall, MIN_WALL) ?? DEFAULTS.minWall,
    };
  } catch {
    return { ...DEFAULTS };
  }
}

/** A saved value, if it is still a number in range. */
function within(value: unknown, range: { min: number; max: number }): number | null {
  return typeof value === 'number' && value >= range.min && value <= range.max ? value : null;
}

export function saveViewerSettings(settings: ViewerSettings) {
  try {
    localStorage.setItem(KEY, JSON.stringify(settings));
  } catch {
    // Not remembered, still applied.
  }
}
