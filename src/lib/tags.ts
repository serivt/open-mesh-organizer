// Tag colors are derived from the id so they stay stable without being stored.

const PALETTE = ['#e0605a', '#e39a3b', '#c9b23a', '#5bb86a', '#3fb0a8', '#5a8ee0', '#8a6fe0', '#d062b0'];

export const tagColor = (id: number) => PALETTE[id % PALETTE.length];
