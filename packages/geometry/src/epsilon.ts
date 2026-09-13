/**
 * Epsilon policy for @opensun/geometry — the only place tolerances are defined.
 *
 * All geometry in this package is in metres (ENU) and radians. Scene extents are
 * bounded by the local tangent-plane approximation (tens of km at most), so
 * coordinate magnitudes stay below ~1e5 m. IEEE-754 doubles carry ~1e-16 relative
 * precision, so accumulated round-off on such coordinates stays below ~1e-11 m.
 * That is why absolute (not relative) epsilons are used: they are safely above
 * round-off and safely below any physically meaningful distance.
 *
 * Rules:
 * - No other module may define a tolerance. Import from here.
 * - Comparisons are written as `Math.abs(x) < EPS_*`, never `x === 0`.
 * - Operation order in every algorithm is fixed (no reordering, no Math.random,
 *   no wall clock), so results are bit-for-bit reproducible.
 */

/** Distances/coordinates closer than this are the same point (metres). */
export const EPS_LENGTH = 1e-9;

/** Signed areas below this are degenerate (square metres). */
export const EPS_AREA = 1e-12;

/**
 * Denominator threshold for "parallel" tests. Applied to cross/dot products of a
 * unit direction with a segment vector (metres), so it has units of metres and
 * sits an order of magnitude below EPS_LENGTH-scale round-off.
 */
export const EPS_PARALLEL = 1e-12;
