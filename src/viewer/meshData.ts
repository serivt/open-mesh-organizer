// Loads the binary mesh format defined in crates/core/src/mesh/wire.rs.

export type Vec3 = [number, number, number];

export interface MeshData {
  triangles: number;
  /** Bounding box in millimetres. */
  min: Vec3;
  max: Vec3;
  /** 9 floats (three xyz vertices) per triangle. */
  positions: Float32Array;
  /** Supports stored in a ChiTuBox project, in the model's frame. */
  supports?: MeshData;
}

const MAGIC = 'OMOM';
const HEADER_LEN = 32;

/**
 * Fetches a mesh, reporting progress as bytes arrive. `total` is null when the
 * size is unknown. Throws the server's message on failure.
 */
export async function loadMesh(
  url: string,
  onProgress: (loaded: number, total: number | null) => void,
  signal: AbortSignal,
): Promise<MeshData> {
  const res = await fetch(url, { signal });
  if (!res.ok) throw new Error((await res.text()) || `HTTP ${res.status}`);

  const total = Number(res.headers.get('Content-Length')) || null;
  if (!res.body || !total) {
    onProgress(0, null);
    return decode(await res.arrayBuffer());
  }

  // Read straight into one preallocated buffer: models can be hundreds of MB.
  const bytes = new Uint8Array(total);
  const reader = res.body.getReader();
  let offset = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    if (offset + value.length > total) throw new Error('response longer than announced');
    bytes.set(value, offset);
    offset += value.length;
    onProgress(offset, total);
  }
  return decode(bytes.buffer.slice(0, offset));
}

export function decode(buffer: ArrayBuffer): MeshData {
  const data = block(buffer, 0);
  // A second block, when present, holds the supports.
  const end = HEADER_LEN + data.triangles * 36;
  if (buffer.byteLength > end) data.supports = block(buffer, end);
  return data;
}

function block(buffer: ArrayBuffer, offset: number): MeshData {
  if (buffer.byteLength < offset + HEADER_LEN) throw new Error('mesh data is truncated');
  const view = new DataView(buffer, offset);
  const magic = String.fromCharCode(...new Uint8Array(buffer, offset, 4));
  if (magic !== MAGIC) throw new Error('unexpected mesh data');

  const triangles = view.getUint32(4, true);
  const f = (i: number) => view.getFloat32(8 + i * 4, true);
  if (buffer.byteLength < offset + HEADER_LEN + triangles * 36) throw new Error('mesh data is truncated');
  return {
    triangles,
    min: [f(0), f(1), f(2)],
    max: [f(3), f(4), f(5)],
    // Zero-copy view. The payload is little-endian, like every platform we ship on.
    positions: new Float32Array(buffer, offset + HEADER_LEN, triangles * 9),
  };
}
