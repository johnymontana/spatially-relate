// Horizontal geometry in a single named metre frame, independent of any store.
const rad = Math.PI / 180;
const finite = Number.isFinite;
const cross = ([x, y], [u, v]) => x * v - y * u;

function direction({ frame, origin, trueDeg, convergenceDeg }) {
  if (typeof frame !== "string" || !frame.trim() ||
      !Array.isArray(origin) || origin.length !== 2 || !finite(origin[0]) || !finite(origin[1]) ||
      !finite(trueDeg) || !finite(convergenceDeg)) throw new RangeError("Invalid metric bearing");
  // +y is grid north. Measure clockwise from it, correcting each station separately.
  const grid = ((trueDeg % 360) - (convergenceDeg % 360)) % 360;
  return [Math.sin(grid * rad), Math.cos(grid * rad)];
}

function offset([x, y], [u, v], along, right = 0) {
  const point = [x + u * along + v * right, y + v * along - u * right];
  if (!point.every(finite)) throw new RangeError("Coordinate overflow");
  return point;
}

function distance(m) {
  if (!finite(m) || m < 0) throw new RangeError("Expected a nonnegative distance");
  return m;
}

export function forward(bearing, rangeM) {
  return offset(bearing.origin, direction(bearing), distance(rangeM));
}

export function lateralError(rangeM, errorDeg) {
  if (!finite(errorDeg) || errorDeg < 0 || errorDeg >= 90)
    throw new RangeError("Expected a half-angle in [0, 90) degrees");
  const half = distance(rangeM) * Math.tan(errorDeg * rad);
  if (!finite(half)) throw new RangeError("Width overflow");
  return half;
}

export function fan(bearing, rangeM, errorDeg) {
  const d = direction(bearing);
  const half = lateralError(rangeM, errorDeg);
  if (!half) throw new RangeError("Expected a nonzero fan width");
  const p = bearing.origin;
  return [p.slice(), offset(p, d, rangeM, half), offset(p, d, rangeM, -half), p.slice()];
}

export function intersect(a, b) {
  const u = direction(a), v = direction(b);
  if (a.frame !== b.frame) throw new RangeError("Bearings must share one frame");
  const det = cross(u, v), dot = u[0] * v[0] + u[1] * v[1];
  if (Math.abs(det) < 1e-12)
    return { kind: dot < 0 ? "opposite" : "parallel", angleDeg: 0, point: null, rangesM: null };

  const angleDeg = Math.atan2(Math.abs(det), Math.abs(dot)) / rad;
  const delta = [b.origin[0] - a.origin[0], b.origin[1] - a.origin[1]];
  // a + t u = b + s v. Reject intersections at either origin, including
  // round-off from trig at the axes, before dividing by a small determinant.
  const t = cross(delta, v), s = cross(delta, u);
  const tolerance = 16 * Number.EPSILON * Math.hypot(...delta);
  if (![t, s, tolerance].every(finite)) throw new RangeError("Coordinate overflow");
  if (Math.min(t * Math.sign(det), s * Math.sign(det)) <= tolerance)
    return { kind: "backward", angleDeg, point: null, rangesM: null };

  const rangesM = [distance(t / det), distance(s / det)];
  return { kind: "forward", angleDeg, point: offset(a.origin, u, rangesM[0]), rangesM };
}

export function fit(rows) {
  if (rows.length < 2) throw new RangeError("Expected at least two bearings");
  const dirs = rows.map(direction);
  const { frame, origin } = rows[0];
  // Work relative to the first origin to retain local precision. Each
  // weighted equation uses the right normal [v,-u] of a unit direction.
  let xx = 0, xy = 0, yy = 0, bx = 0, by = 0;
  for (const [i, row] of rows.entries()) {
    const w = row.weight;
    if (row.frame !== frame || !finite(w) || w <= 0)
      throw new RangeError("Expected a common frame and positive finite weights");
    const [u, v] = dirs[i];
    const b = v * (row.origin[0] - origin[0]) - u * (row.origin[1] - origin[1]);
    xx += w * v * v;
    xy -= w * u * v;
    yy += w * u * u;
    bx += w * v * b;
    by -= w * u * b;
  }
  const det = xx * yy - xy * xy;
  if (![det, bx, by].every(finite)) throw new RangeError("Fit overflow");
  if (det <= 16 * Number.EPSILON * (xx + yy) ** 2) return null;
  const x = (bx * yy - xy * by) / det, y = (xx * by - bx * xy) / det;
  const point = offset(origin, [x, y], 1);
  const tolerance = 16 * Number.EPSILON * Math.max(Math.abs(point[0]), Math.abs(point[1]),
    Math.abs(x), Math.abs(y), 1);
  const rangesM = [], residualsM = [];
  for (const [i, row] of rows.entries()) {
    const dx = x - (row.origin[0] - origin[0]), dy = y - (row.origin[1] - origin[1]);
    const [u, v] = dirs[i];
    const range = dx * u + dy * v, residual = dx * v - dy * u;
    if (!finite(range) || !finite(residual)) throw new RangeError("Fit overflow");
    if (range <= tolerance) return null;
    rangesM.push(range);
    residualsM.push(residual);
  }
  return { point, rangesM, residualsM };
}
