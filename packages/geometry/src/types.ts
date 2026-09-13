/** Geographic position, WGS84. Degrees — this is the only degree-valued type. */
export type LonLatDeg = { readonly lon: number; readonly lat: number };

/** Horizontal local ENU position, metres. e = east, n = north. */
export type Vec2 = { readonly e: number; readonly n: number };

/** Local ENU position, metres. u = up. */
export type Vec3 = { readonly e: number; readonly n: number; readonly u: number };

/**
 * Closed ring of ENU vertices. The closing edge (last -> first) is implicit;
 * do NOT repeat the first vertex.
 */
export type Ring = readonly Vec2[];

/**
 * Polygon with holes in ENU. Orientation is not required by any function here
 * (all of them are orientation-agnostic); use `signedArea` if you need it.
 */
export type PolygonWithHoles = {
  readonly outer: Ring;
  readonly holes: readonly Ring[];
};

/** Axis-aligned bounding box in ENU, metres. */
export type Aabb = {
  readonly minE: number;
  readonly minN: number;
  readonly maxE: number;
  readonly maxN: number;
};

/**
 * Vertical prism: a footprint extruded between two absolute ENU heights.
 * `baseHeight` and `roofHeight` are u-coordinates in metres, baseHeight < roofHeight.
 */
export type Prism = {
  readonly footprint: PolygonWithHoles;
  readonly baseHeight: number;
  readonly roofHeight: number;
};
