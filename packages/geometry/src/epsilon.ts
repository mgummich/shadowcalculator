/**
 * Epsilon policy for @opensun/geometry — the only place tolerances are defined.
 *
 * Scale bound: all geometry here is ENU metres within a local tangent plane, so
 * coordinate magnitudes stay below 1e5 m (100 km). IEEE-754 doubles carry a
 * relative precision of 2^-53 ~ 1.1e-16, so the absolute round-off floor on a
 * coordinate of that magnitude is ~1.1e-11 m, and a few chained operations put
 * it near 1e-10 m. Every tolerance below is derived from that floor, which is
 * why absolute (not relative) epsilons are sound here.
 *
 * Rules:
 * - No other module may define a tolerance. Import from here.
 * - Each tolerance states its units. A metre-valued tolerance is never applied
 *   to a dimensionless quantity, and vice versa.
 * - Comparisons are written as `Math.abs(x) < EPS_*`, never `x === 0`.
 * - Operation order in every algorithm is fixed (no reordering, no Math.random,
 *   no wall clock), so results are reproducible.
 */

/**
 * METRES. Distances closer than this are the same point; also the width of the
 * "on the boundary" band. One order above the ~1e-10 m round-off floor, and far
 * below any physically meaningful distance (a 1 nm building edge is not a thing).
 *
 * Also used for the ray-vs-segment parallel test, whose denominator
 * `segment x direction` is metres times a unit vector, so it shares both the
 * units and the round-off floor. That denominator equals |segment| * sin(angle),
 * so for a 10 m wall this rejects crossing angles below ~1e-10 rad.
 */
export const EPS_LENGTH = 1e-9;

/**
 * DIMENSIONLESS. Threshold for "this component of a unit direction vector is
 * zero". Components are bounded by 1, so their round-off floor is ~1e-16; 1e-12
 * clears it by four orders while still treating only genuinely degenerate
 * directions as degenerate (an angle of 1e-12 rad off horizontal).
 */
export const EPS_DIR = 1e-12;

/**
 * DIMENSIONLESS. Minimum sin(sun altitude) for which a shadow is projected.
 *
 * Unlike a ray cast, shadow projection EMITS coordinates: the shadow of an
 * obstacle h metres above the plane extends h / sin(altitude). Without a floor
 * on sin(altitude) the emitted coordinates leave the 1e5 m scale bound above and
 * the other tolerances stop being valid. At 1e-3 an obstacle 100 m above the
 * plane casts at most 1e5 m, exactly the bound; taller obstacles scale the
 * extent proportionally, so a caller modelling a 500 m tower gets 5e5 m and must
 * raise its own floor.
 *
 * Physically this is an altitude of 0.057 deg — an order of magnitude inside the
 * sun's own 0.26 deg disc radius, so no observable geometry is discarded.
 */
export const EPS_SIN = 1e-3;
