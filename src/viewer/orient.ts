// Scores for the Orient action: how printing would go with each side of the model
// facing the plate, from the parts Rust measures (`orient/...`). Each part is taken
// against the worst orientation's, so the score says how an orientation compares
// with the others of the same model: 0 the best of them, 1 the worst.

export interface OrientParts {
  /** Share of the surface that needs supports, 0 to 1. */
  overhang: number;
  islands: number;
  /** Liquid held in hollows opening towards the plate, in mm³. */
  cups: number;
  /** Share of the surface lying flat towards the plate, 0 to 1. */
  flat: number;
  /** Height above the plate, in mm. */
  height: number;
}

export interface Survey {
  /** Directions of the scaled model facing the plate, 3 floats each. */
  downs: Float32Array;
  parts: OrientParts[];
  /** Score of each direction, 0 (best of them) to 1 (worst). */
  scores: Float32Array;
  /** Score `rate` gives before stretching to 0..1, to rate other orientations alike. */
  low: number;
  high: number;
  worst: OrientParts;
}

/** How much each part weighs: supports and islands most, height least. */
const WEIGHTS: OrientParts = { overhang: 0.35, islands: 0.2, cups: 0.25, flat: 0.15, height: 0.05 };
const KEYS = Object.keys(WEIGHTS) as (keyof OrientParts)[];

/** The survey from `orient/...`: 8 floats per direction (direction, then the parts). */
export function readSurvey(buffer: ArrayBuffer): Survey {
  const f = new Float32Array(buffer);
  const count = f.length / 8;
  const downs = new Float32Array(count * 3);
  const parts: OrientParts[] = [];
  for (let i = 0; i < count; i++) {
    downs.set(f.subarray(i * 8, i * 8 + 3), i * 3);
    const [overhang, islands, cups, flat, height] = f.subarray(i * 8 + 3, i * 8 + 8);
    parts.push({ overhang, islands, cups, flat, height });
  }
  const worst = Object.fromEntries(
    KEYS.map((k) => [k, Math.max(1e-9, ...parts.map((p) => p[k]))]),
  ) as unknown as OrientParts;
  const raw = parts.map((p) => weigh(p, worst));
  const low = Math.min(...raw);
  const high = Math.max(...raw);
  const scores = Float32Array.from(raw, (s) => (high > low ? (s - low) / (high - low) : 0));
  return { downs, parts, scores, low, high, worst };
}

function weigh(parts: OrientParts, worst: OrientParts): number {
  return KEYS.reduce((sum, k) => sum + (WEIGHTS[k] * parts[k]) / worst[k], 0);
}

/** The score of an orientation measured on its own, on the survey's scale. */
export function rate(parts: OrientParts, survey: Survey): number {
  const s = weigh(parts, survey.worst);
  return survey.high > survey.low ? Math.min(1, Math.max(0, (s - survey.low) / (survey.high - survey.low))) : 0;
}

/** Share of the surveyed orientations scoring worse than `score`, 0 to 1. */
export function better(score: number, survey: Survey): number {
  let worse = 0;
  for (const s of survey.scores) if (s > score) worse++;
  return worse / survey.scores.length;
}

/**
 * The best orientations, at least `apart` degrees from each other so they are
 * really different ways to lay the model.
 */
export function bestOf(survey: Survey, count: number, apart = 35): number[] {
  const order = [...survey.scores.keys()].sort((a, b) => survey.scores[a] - survey.scores[b]);
  const limit = Math.cos((apart * Math.PI) / 180);
  const picked: number[] = [];
  const d = survey.downs;
  for (const i of order) {
    if (picked.every((j) => d[i * 3] * d[j * 3] + d[i * 3 + 1] * d[j * 3 + 1] + d[i * 3 + 2] * d[j * 3 + 2] < limit)) {
      picked.push(i);
      if (picked.length === count) break;
    }
  }
  return picked;
}
