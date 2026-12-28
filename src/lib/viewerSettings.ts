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
  /** The printer the cut pieces are fitted for, which sets the clearance at first. */
  cutPrinter: 'resin' | 'fdm';
  /** Room around a pin in its socket, mm. */
  cutClearance: number;
  /** Material taken off between the faces of a cut, mm. */
  cutGap: number;
  /** The connector new cuts get. */
  cutShape: 'none' | 'round' | 'square' | 'magnet';
  cutDiameter: number;
  cutLength: number;
  /** Radius of the ruler's circle, mm. */
  measureRadius: number;
}

const KEY = 'omo.viewer';

export const LAYER_HEIGHT = { min: 0.01, max: 1 };
export const PANEL_WIDTH = { min: 200, max: 480, default: 240 };
export const HOLLOW_WALL = { min: 0.5, max: 10 };
export const SEGMENT_SENSITIVITY = { min: 0, max: 100 };
export const BRUSH_SIZE = { min: 0.5, max: 30 };
export const DRILL_DIAMETER = { min: 0.5, max: 10 };
export const MIN_WALL = { min: 0.1, max: 10 };
export const CUT_CLEARANCE = { min: 0, max: 2 };
export const CUT_GAP = { min: 0, max: 5 };
export const CUT_DIAMETER = { min: 1, max: 30 };
export const CUT_LENGTH = { min: 1, max: 50 };
export const MEASURE_RADIUS = { min: 0.5, max: 1000 };
/** Clearance that usually fits on each kind of printer, mm. */
export const PRINTER_CLEARANCE = { resin: 0.15, fdm: 0.3 };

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
  cutPrinter: 'resin',
  cutClearance: PRINTER_CLEARANCE.resin,
  cutGap: 0,
  cutShape: 'round',
  cutDiameter: 4,
  cutLength: 4,
  measureRadius: 25,
};

const SHAPES = ['none', 'round', 'square', 'magnet'] as const;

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
      cutPrinter: saved?.cutPrinter === 'fdm' ? 'fdm' : 'resin',
      cutClearance: within(saved?.cutClearance, CUT_CLEARANCE) ?? DEFAULTS.cutClearance,
      cutGap: within(saved?.cutGap, CUT_GAP) ?? DEFAULTS.cutGap,
      cutShape: SHAPES.includes(saved?.cutShape) ? saved.cutShape : DEFAULTS.cutShape,
      cutDiameter: within(saved?.cutDiameter, CUT_DIAMETER) ?? DEFAULTS.cutDiameter,
      cutLength: within(saved?.cutLength, CUT_LENGTH) ?? DEFAULTS.cutLength,
      measureRadius: within(saved?.measureRadius, MEASURE_RADIUS) ?? DEFAULTS.measureRadius,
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
