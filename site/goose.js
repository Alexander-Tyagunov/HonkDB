// The mascot as a cloud of dots: points on the surface of its 3D model, and a coarse mesh just inside them.
// goose.bin and goose.json come from the script that builds the model. All numbers in goose.bin are little-endian.

/** Reads the points, the mesh and the parts. */
export function readGoose(buffer, facts) {
  const { points, corners, triangles, scale, parts } = facts, view = new DataView(buffer);
  const place = (at) => [0, 2, 4].map((k) => view.getInt16(at + k, true) * scale);
  const dots = new Float32Array(points * 8), mesh = new Float32Array(corners * 4);
  for (let i = 0; i < points; i++) {
    const at = i * 10, normal = direction(view.getInt8(at + 6) / 127, view.getInt8(at + 7) / 127);
    dots.set([...place(at), view.getUint8(at + 9), ...normal, view.getUint8(at + 8)], i * 8);
  }
  const first = points * 10, last = first + corners * 8;
  for (let i = 0; i < corners; i++) mesh.set([...place(first + i * 8), view.getUint8(first + i * 8 + 6)], i * 4);
  const faces = Uint16Array.from({ length: triangles * 3 }, (_, i) => view.getUint16(last + i * 2, true));
  return { dots, mesh, faces, parts, colors: [facts.colors, facts.colors_dark].map(linear) };
}

/** A direction from the two numbers of an octahedral map. */
function direction(a, b) {
  const z = 1 - Math.abs(a) - Math.abs(b), t = Math.max(-z, 0);
  const x = a - Math.sign(a) * t, y = b - Math.sign(b) * t, length = Math.hypot(x, y, z);
  return [x / length, y / length, z / length];
}

const linear = (colors) =>
  new Float32Array(colors.flatMap((hex) => [1, 3, 5].map((i) => (parseInt(hex.slice(i, i + 2), 16) / 255) ** 2.2)));

/** One matrix for each part. `angles` has degrees by the name of the part, and a part also turns with its parent. */
export function partMatrices(parts, angles) {
  const out = new Float32Array(parts.length * 16);
  parts.forEach(({ name, parent, at, axis: [x, y, z], degrees: [low, high] }, i) => {
    const a = (Math.min(Math.max(angles[name] ?? 0, low), high) * Math.PI) / 180;
    const c = Math.cos(a), s = Math.sin(a), t = 1 - c;
    const turn = [
      [t * x * x + c, t * x * y + s * z, t * x * z - s * y],
      [t * x * y - s * z, t * y * y + c, t * y * z + s * x],
      [t * x * z + s * y, t * y * z - s * x, t * z * z + c],
    ];
    const move = [0, 1, 2].map((k) => at[k] - turn[0][k] * at[0] - turn[1][k] * at[1] - turn[2][k] * at[2]);
    const own = [...turn[0], 0, ...turn[1], 0, ...turn[2], 0, ...move, 1];
    out.set(parent === null ? own : product(out.subarray(parent * 16, parent * 16 + 16), own), i * 16);
  });
  return out;
}

/** The matrix that does `b` first and then `a`. Both are lists of columns. */
const product = (a, b) =>
  Array.from({ length: 16 }, (_, i) => [0, 1, 2, 3].reduce((sum, k) => sum + a[k * 4 + (i % 4)] * b[(i & 12) + k], 0));
