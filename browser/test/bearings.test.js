import { test } from "node:test";
import assert from "node:assert/strict";
import { fan, fit, forward, intersect, lateralError } from "@johnymontana/spatially-relate/bearings";

const sight = (origin, trueDeg, convergenceDeg = 0) => ({ frame: "yard", origin, trueDeg, convergenceDeg });
const near = (actual, expected, tol = 1e-9) =>
  assert(Math.abs(actual - expected) <= tol, actual + " should be near " + expected);
const north = sight([10, 20], 0);

test("true clockwise azimuth converts at each origin, with north wrap", () => {
  const east = sight([2, 31], 92, 2);
  const a = { ...north, trueDeg: 359, convergenceDeg: -1 };
  const result = intersect(a, east);
  assert.equal(result.kind, "forward");
  near(result.angleDeg, 90);
  near(result.rangesM[0], 11);
  near(result.rangesM[1], 8);
  near(result.point[0], 10);
  near(result.point[1], 31);
  assert.deepEqual(forward(a, 11), [10, 31]);
  assert.deepEqual(forward({ ...east, trueDeg: -268 }, 8), [10, 31]);
  const swapped = intersect(east, a);
  assert.deepEqual(swapped.point, result.point);
  assert.deepEqual(swapped.rangesM, result.rangesM.slice().reverse());
});

test("a geodesic control in UTM 30N resolves within 20 cm", () => {
  // Reproduce with terrain.frame.Frame(32630).en and .convergence at each
  // lon/lat below. terrain.frame.inverse(origin, goal)[0] uses WGS84.
  // These are initial angles, not projected straight-line bearings.
  const frame = "EPSG:32630";
  const a = { frame, origin: [568649.705, 5761510.317], // (-2, 52)
    trueDeg: 23.75546481017333, convergenceDeg: 0.7880413151190724 };
  const b = { frame, origin: [577539.325, 5763865.404], // (-1.87, 52.02)
    trueDeg: 315.41867905536066, convergenceDeg: 0.8907390110488964 };
  const result = intersect(a, b);
  assert.equal(result.kind, "forward");
  const [x, y] = result.point;
  assert(Math.hypot(x - 571969.605, y - 5769344.038) < 0.2); // (-1.95, 52.07)
});

test("divergent, collinear and origin-only intersections disclose no point", () => {
  for (const [b, kind] of [
    [sight([2, 50], 360), "parallel"],
    [sight([10, 70], 0), "parallel"],
    [sight([10, 70], 180), "opposite"],
    [sight([13, 70], 180), "opposite"],
    [sight([10, 20], 45), "backward"],
    [sight([18, 20], 270), "backward"],
    [sight([2, 10], 90), "backward"],
    [sight([18, 30], 90), "backward"],
  ]) {
    for (const result of [intersect(north, b), intersect(b, north)]) {
      assert.equal(result.kind, kind);
      assert.equal(result.point, null);
      assert.equal(result.rangesM, null);
    }
  }
});

test("angle is the smaller crossing angle even for nearly opposed directions", () => {
  for (const deg of [5, 175]) {
    const result = intersect(north, sight([8, 50], deg));
    assert.equal(result.kind, "forward");
    near(result.angleDeg, 5);
  }
});

test("weighted perpendicular fit returns residuals and requires all rays to be forward", () => {
  const a = { ...north, weight: 3 };
  const b = { ...sight([2, 30], 90), weight: 1 };
  const c = { ...sight([14, 21], 0), weight: 1 };
  const result = fit([a, b, c]);
  near(result.point[0], 11);
  near(result.point[1], 30);
  [1, 0, -3].forEach((v, i) => near(result.residualsM[i], v));
  [10, 9, 9].forEach((v, i) => near(result.rangesM[i], v));
  assert.equal(fit([a, c]), null);
  assert.equal(fit([a, b, { ...c, trueDeg: 180 }]), null);
  assert.equal(fit([a, { ...b, origin: [2, 20] }]), null);
  assert.throws(() => fit([a]), RangeError);
  assert.throws(() => fit([a, { ...b, weight: 0 }]), RangeError);
  assert.throws(() => fit([a, { ...b, frame: "other" }]), RangeError);
});

test("counterclockwise fan at fixed along-axis distance widens on both sides", () => {
  near(lateralError(10000, 0.5), 87.269, 0.001);
  near(lateralError(0, 0), 0);
  const [base, right, left, end] = fan(north, 1000, 5);
  const d = lateralError(1000, 5);
  assert.deepEqual(base, north.origin);
  assert.deepEqual(base, end);
  assert.deepEqual(right, [10 + d, 1020]);
  assert.deepEqual(left, [10 - d, 1020]);
  near(lateralError(2000, 5), 2 * d);
});

test("a common named metre frame and finite geometry are required", () => {
  for (const bad of [
    { frame: "" }, { frame: "other" }, { origin: [0] }, { origin: [0, 0, 1] },
    { origin: [NaN, 0] }, { trueDeg: Infinity }, { convergenceDeg: undefined },
  ]) assert.throws(() => intersect(north, { ...north, ...bad }), RangeError);
  for (const range of [-1, NaN, Infinity]) assert.throws(() => forward(north, range), RangeError);
  for (const error of [NaN, -1, 90, 180]) assert.throws(() => fan(north, 1, error), RangeError);
  assert.throws(() => lateralError(Number.MAX_VALUE, 89), RangeError);
  assert.throws(() => fan(north, 0, 5), RangeError);
  assert.throws(() => fan(north, 1, 0), RangeError);
});
