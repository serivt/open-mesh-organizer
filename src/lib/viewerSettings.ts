// Viewer settings, remembered on this machine; storage may be unavailable.

export interface ViewerSettings {
  /** Layer height of the layer preview, in mm. */
  layerHeight: number;
}

const KEY = 'omo.viewer';
const DEFAULTS: ViewerSettings = { layerHeight: 0.05 };

export const LAYER_HEIGHT = { min: 0.01, max: 1 };

export function loadViewerSettings(): ViewerSettings {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    const layerHeight = saved?.layerHeight;
    if (typeof layerHeight === 'number' && layerHeight >= LAYER_HEIGHT.min && layerHeight <= LAYER_HEIGHT.max) {
      return { ...DEFAULTS, layerHeight };
    }
  } catch {
    // Fall through to the defaults.
  }
  return { ...DEFAULTS };
}

export function saveViewerSettings(settings: ViewerSettings) {
  try {
    localStorage.setItem(KEY, JSON.stringify(settings));
  } catch {
    // Not remembered, still applied.
  }
}
