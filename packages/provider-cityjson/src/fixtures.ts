// Hand-written CityJSON 1.1 fixtures for tests. Kept minimal and readable —
// only the fields this provider reads. No network, no real datasets.

interface Doc {
  type: "CityJSON";
  version: string;
  transform?: { scale: [number, number, number]; translate: [number, number, number] };
  metadata?: Record<string, unknown>;
  CityObjects: Record<string, unknown>;
  vertices: number[][];
}

const doc = (partial: Omit<Doc, "type" | "version"> & { version?: string }): Doc => ({
  type: "CityJSON",
  version: partial.version ?? "1.1",
  ...partial,
});

/** LoD1 cube, no semantics: footprint (0,0)-(0.001,0.001), height 0..5. */
export const boxDoc = doc({
  CityObjects: {
    "box-1": {
      type: "Building",
      geometry: [
        {
          type: "Solid",
          lod: "1.2",
          boundaries: [
            [
              [[0, 1, 2, 3]], // bottom (ground)
              [[4, 5, 6, 7]], // top
              [[0, 1, 5, 4]], // walls
              [[1, 2, 6, 5]],
              [[2, 3, 7, 6]],
              [[3, 0, 4, 7]],
            ],
          ],
        },
      ],
    },
  },
  vertices: [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [0, 0, 5],
    [1, 0, 5],
    [1, 1, 5],
    [0, 1, 5],
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
});

/**
 * LoD2 solid with a gabled roof: walls to z=3 (eaves), ridge at z=5.
 * Semantics distinguish GroundSurface/WallSurface/RoofSurface.
 * Footprint square (0,0)-(0.001,0.001); vertices 8,9 are the ridge line.
 */
export const pitchedRoofDoc = doc({
  CityObjects: {
    "pitched-1": {
      type: "Building",
      attributes: { roofType: "gabled" },
      geometry: [
        {
          type: "Solid",
          lod: "2.2",
          boundaries: [
            [
              [[0, 1, 2, 3]], // 0: ground
              [[0, 1, 5, 4]], // 1: wall (south)
              [[1, 2, 6, 5]], // 2: wall (east) — degenerate gable end, fine for a fixture
              [[2, 3, 7, 6]], // 3: wall (north)
              [[3, 0, 4, 7]], // 4: wall (west) — degenerate gable end
              [[4, 5, 9, 8]], // 5: roof slope (south)
              [[6, 7, 8, 9]], // 6: roof slope (north)
            ],
          ],
          semantics: {
            surfaces: [
              { type: "GroundSurface" },
              { type: "WallSurface" },
              { type: "RoofSurface" },
            ],
            values: [[0, 1, 1, 1, 1, 2, 2]],
          },
        },
      ],
    },
  },
  vertices: [
    [0, 0, 0], // 0
    [1, 0, 0], // 1
    [1, 1, 0], // 2
    [0, 1, 0], // 3
    [0, 0, 3], // 4 eave
    [1, 0, 3], // 5 eave
    [1, 1, 3], // 6 eave
    [0, 1, 3], // 7 eave
    [1, 0.5, 5], // 8 ridge
    [0, 0.5, 5], // 9 ridge
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
});

/** A Building with two BuildingParts, linked both by `children` and by `parents`. */
export const buildingPartDoc = doc({
  CityObjects: {
    parent: { type: "Building", children: ["part-a"] },
    "part-a": {
      type: "BuildingPart",
      parents: ["parent"],
      attributes: { measuredHeight: 6 },
      geometry: [
        {
          type: "MultiSurface",
          lod: "1",
          boundaries: [[[0, 1, 2, 3]]],
        },
      ],
    },
  },
  vertices: [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
});

/** Two Buildings plus one unrelated CityObject type (skipped, not a failure). */
export const multiBuildingDoc = doc({
  CityObjects: {
    "b-1": {
      type: "Building",
      attributes: { measuredHeight: 4 },
      geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[0, 1, 2, 3]]] }],
    },
    "b-2": {
      type: "Building",
      attributes: { measuredHeight: 4 },
      geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[4, 5, 6, 7]]] }],
    },
    "road-1": { type: "Road", geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[0, 1, 4, 5]]] }] },
  },
  vertices: [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [2, 0, 0],
    [3, 0, 0],
    [3, 1, 0],
    [2, 1, 0],
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
});

/** One building with an out-of-range vertex index, one with a 2-vertex ring, one valid. */
export const invalidGeometryDoc = doc({
  CityObjects: {
    "bad-index": {
      type: "Building",
      geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[0, 1, 2, 99]]] }],
    },
    "bad-ring": {
      type: "Building",
      geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[0, 1]]] }],
    },
    good: {
      type: "Building",
      attributes: { measuredHeight: 5 },
      geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[0, 1, 2, 3]]] }],
    },
  },
  vertices: [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
});

/**
 * Non-trivial transform: scale/translate that is NOT 0.001/0, chosen so a
 * quantisation bug (e.g. forgetting `translate`, or using scale=1) produces a
 * clearly wrong footprint instead of a subtly-off one.
 */
export const transformDoc = doc({
  CityObjects: {
    shifted: {
      type: "Building",
      attributes: { measuredHeight: 4 },
      geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[0, 1, 2, 3]]] }],
    },
  },
  // Integer grid vertices; real coords = vertex * scale + translate.
  vertices: [
    [0, 0, 0],
    [100, 0, 0],
    [100, 100, 0],
    [0, 100, 0],
  ],
  transform: { scale: [0.0001, 0.0001, 1], translate: [13.5, 52.25, 0] },
});

/** Building at an absolute elevation of 500 m (e.g. a mountain village), 4 m tall. */
export const absoluteElevationDoc = doc({
  CityObjects: {
    "high-1": {
      type: "Building",
      geometry: [{ type: "Solid", lod: "1", boundaries: [[[[0, 1, 2, 3]], [[4, 5, 6, 7]], [[0, 1, 5, 4]], [[1, 2, 6, 5]], [[2, 3, 7, 6]], [[3, 0, 4, 7]]]] }],
    },
  },
  vertices: [
    [0, 0, 500],
    [1, 0, 500],
    [1, 1, 500],
    [0, 1, 500],
    [0, 0, 504],
    [1, 0, 504],
    [1, 1, 504],
    [0, 1, 504],
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
});

/** Document declaring an unsupported (projected) CRS. */
export const unsupportedCrsDoc = doc({
  metadata: { referenceSystem: "https://www.opengis.net/def/crs/EPSG/0/7415" },
  CityObjects: {
    "b-1": {
      type: "Building",
      attributes: { measuredHeight: 4 },
      geometry: [{ type: "MultiSurface", lod: "1", boundaries: [[[0, 1, 2, 3]]] }],
    },
  },
  vertices: [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
  ],
  transform: { scale: [0.001, 0.001, 1], translate: [0, 0, 0] },
});
