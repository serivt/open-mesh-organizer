// Viewer settings, remembered on this machine; storage may be unavailable.

export interface ViewerSettings {
  /** Layer height of the layer preview, in mm. */
  layerHeight: number;
  /** Width of the side panel, in px. */
  panelWidth: number;
}

const KEY = 'omo.viewer';

export const LAYER_HEIGHT = { min: 0.01, max: 1 };
export const PANEL_WIDTH = { min: 200, max: 480, default: 240 };

const DEFAULTS: ViewerSettings = { layerHeight: 0.05, panelWidth: PANEL_WIDTH.default };

export function loadViewerSettings(): ViewerSettings {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    return {
      layerHeight: within(saved?.layerHeight, LAYER_HEIGHT) ?? DEFAULTS.layerHeight,
      panelWidth: within(saved?.panelWidth, PANEL_WIDTH) ?? DEFAULTS.panelWidth,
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
