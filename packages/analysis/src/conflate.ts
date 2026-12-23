/**
 * Cross-provider conflation: many providers' accounts of the world become one
 * world model.
 *
 *   normalized candidates -> identity/dedup -> field-level selection -> features
 *
 * Two properties matter more than coverage here:
 *
 * 1. DETERMINISM. Same candidates in, byte-identical buildings out, whatever
 *    order the providers answered in. Every step sorts first and every tie is
 *    broken by an explicit rule, never by input order or map iteration.
 * 2. BIAS AGAINST FALSE MERGES. Merging two neighbouring terraced houses into
 *    one building silently deletes a real shadow caster. Failing to merge a
 *    duplicate only draws one building twice in the same place. The first error
 *    is invisible and wrong; the second is visible and nearly harmless. Every
 *    threshold below is therefore set to refuse when unsure.
 *
 * Conflicts are RECORDED, never averaged: `docs/DATA_MODEL.md` documents the
 * policy and `validation/data-quality` pins it to fixtures.
 */
import {
  HEIGHT_METHOD_RANK,
  type BuildingCandidate,
  type BuildingObstacle,
  type DataQualityIssue,
  type DataQualityLevel,
  type DataQualityResult,
  type DataSourceRef,
  type HeightMethod,
  type HeightQuality,
  type HeightResult,
  type RoofResult,
  type SceneOrigin,
  type SourceConflict,
} from "@opensun/data-model";
import {
  boundsDisjoint,
  centroidDistanceMetres,
  footprintIoU,
  toMetricFootprint,
  type MetricFootprint,
} from "./footprint-overlap.js";

// ---------------------------------------------------------------------------
// Policy constants. Every one of these is a judgement call, so each says what
// it is defending against.
// ---------------------------------------------------------------------------

/**
 * Two footprints are the same building only above this overlap. Two buildings
 * sharing a party wall score ~0, so the threshold is nowhere near them; a
 * re-digitised copy of the same outline scores >0.9. The gap between those two
 * populations is enormous, which is why a coarse sampled IoU suffices.
 */
const MIN_MERGE_IOU = 0.6;

/** A second gate on the same decision: far-apart centroids never merge, whatever the IoU. */
const MAX_MERGE_CENTROID_M = 25;

/** Below this overlap the two selected footprints genuinely disagree and it is recorded. */
const FOOTPRINT_AGREEMENT_IOU = 0.9;

/** Heights differing by more than the larger of these two are a recorded conflict. */
const HEIGHT_CONFLICT_ABS_M = 2;
const HEIGHT_CONFLICT_REL = 0.15;

/** Applied once, here, when NO candidate in a group knows a height. */
const DEFAULT_BUILDING_HEIGHT_M = 8;

/**
 * Tie-break order when two candidates are otherwise equally good. Earlier wins.
 * Rationale: a surveyed municipal 3D model beats a global conflation beats a
 * volunteer map, for the FOOTPRINT specifically. It never overrides a quality
 * level — it only breaks exact ties, so a better OSM height still beats a worse
 * CityJSON one.
 */
const DEFAULT_PROVIDER_TRUST: readonly string[] = ["cityjson", "overture", "osm"];

const LEVEL_RANK: Readonly<Record<DataQualityLevel, number>> = {
  authoritative: 5,
  explicit: 4,
  derived: 3,
  inferred: 2,
  default: 1,
  unknown: 0,
};

const METHOD_TO_LEGACY: Readonly<Record<HeightMethod, HeightQuality>> = {
  "authoritative-lod": "surveyed",
  "explicit-tag": "explicit",
  "geometry-derived": "derived",
  levels: "levels",
  "type-inference": "inferred",
  "fallback-constant": "default",
};

export type ConflateOptions = {
  readonly defaultBuildingHeightMetres?: number;
  /** Earlier provider ids win exact ties. Unlisted providers sort after listed ones. */
  readonly providerTrust?: readonly string[];
};

/** One real-world building, and every candidate that claimed to describe it. */
export type CandidateGroup = {
  /** The winning footprint's candidateId; also the resulting building's id. */
  readonly id: string;
  readonly members: readonly BuildingCandidate[];
  /** How the members were tied together, for explainability. */
  readonly matchedBy: "single" | "cross-reference" | "geometry";
};

export type ConflateMetrics = {
  readonly candidateCount: number;
  readonly buildingCount: number;
  readonly dedupMatches: number;
  readonly crossReferenceMatches: number;
  readonly geometryMatches: number;
  readonly conflicts: number;
  readonly heightByMethod: Readonly<Record<HeightMethod, number>>;
};

export type ConflateResult = {
  readonly buildings: readonly BuildingObstacle[];
  readonly groups: readonly CandidateGroup[];
  readonly metrics: ConflateMetrics;
};

const ZERO_BY_METHOD: Readonly<Record<HeightMethod, number>> = {
  "authoritative-lod": 0,
  "explicit-tag": 0,
  "geometry-derived": 0,
  levels: 0,
  "type-inference": 0,
  "fallback-constant": 0,
};

/** The rollup a scene assembled without the provider pipeline reports. */
export const NO_CONFLATION: ConflateMetrics = {
  candidateCount: 0,
  buildingCount: 0,
  dedupMatches: 0,
  crossReferenceMatches: 0,
  geometryMatches: 0,
  conflicts: 0,
  heightByMethod: ZERO_BY_METHOD,
};

const sourceKey = (s: DataSourceRef): string => `${s.provider}:${s.sourceId ?? ""}`;

const trustRank = (provider: string, trust: readonly string[]): number => {
  const i = trust.indexOf(provider);
  return i === -1 ? trust.length : i;
};

/** Total order on candidates: quality first, then trust, then id. Never input order. */
function bestBy<T>(
  members: readonly BuildingCandidate[],
  pick: (c: BuildingCandidate) => T | undefined,
  rank: (v: T) => number,
  trust: readonly string[],
): { candidate: BuildingCandidate; value: T } | undefined {
  let best: { candidate: BuildingCandidate; value: T } | undefined;
  for (const c of members) {
    const value = pick(c);
    if (value === undefined) continue;
    if (best === undefined) {
      best = { candidate: c, value };
      continue;
    }
    const d = rank(value) - rank(best.value);
    if (d > 0) {
      best = { candidate: c, value };
      continue;
    }
    if (d < 0) continue;
    const t = trustRank(c.source.provider, trust) - trustRank(best.candidate.source.provider, trust);
    if (t < 0 || (t === 0 && c.candidateId < best.candidate.candidateId)) best = { candidate: c, value };
  }
  return best;
}

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

class DisjointSet {
  private readonly parent: number[];
  constructor(n: number) {
    this.parent = Array.from({ length: n }, (_, i) => i);
  }
  find(i: number): number {
    let r = i;
    while (this.parent[r] !== r) r = this.parent[r]!;
    while (this.parent[i] !== r) {
      const next = this.parent[i]!;
      this.parent[i] = r;
      i = next;
    }
    return r;
  }
  union(a: number, b: number): boolean {
    const ra = this.find(a);
    const rb = this.find(b);
    if (ra === rb) return false;
    // Union toward the lower index so the result does not depend on call order.
    if (ra < rb) this.parent[rb] = ra;
    else this.parent[ra] = rb;
    return true;
  }
}

/**
 * Candidates that must never be merged with each other, regardless of overlap:
 *
 * - Same provider. A provider does not duplicate itself, and two records it
 *   kept apart (a building and its neighbour, two wings of a complex) were kept
 *   apart on purpose. Merging them would destroy information the provider had.
 * - Part vs whole. A `BuildingPart` sits inside its parent's footprint and
 *   would always score a high IoU against it; that is containment, not
 *   identity. Parts stay separate obstacles so a stepped building keeps its
 *   real silhouette.
 */
const mayMergeGeometrically = (a: BuildingCandidate, b: BuildingCandidate): boolean =>
  a.source.provider !== b.source.provider && (a.isPart ?? false) === (b.isPart ?? false);

/**
 * Whether any pair inside a group is tied by a trusted cross-reference. Derived
 * from the members rather than accumulated during the merges: a group can be
 * built by a mix of both kinds, and the root of a union-find set changes as it
 * grows, so an accumulated flag would report whichever merge happened last.
 */
const tiedByCrossRef = (members: readonly BuildingCandidate[]): boolean =>
  members.some((a) =>
    members.some(
      (b) =>
        a !== b &&
        mayMergeGeometrically(a, b) &&
        (a.crossRefs ?? []).some((r) => r.provider === b.source.provider && r.sourceId === b.source.sourceId),
    ),
  );

// ---------------------------------------------------------------------------
// Field-level selection
// ---------------------------------------------------------------------------

const mergeSources = (members: readonly BuildingCandidate[]): readonly DataSourceRef[] => {
  const seen = new Map<string, DataSourceRef>();
  for (const c of members) if (!seen.has(sourceKey(c.source))) seen.set(sourceKey(c.source), c.source);
  return [...seen.values()].sort((a, b) => (sourceKey(a) < sourceKey(b) ? -1 : 1));
};

const fallbackHeight = (
  members: readonly BuildingCandidate[],
  metres: number,
): HeightResult => ({
  value: metres,
  method: "fallback-constant",
  quality: {
    level: "default",
    issues: ["missing-height", "default-height"],
    sources: mergeSources(members),
    assumptions: [
      `no provider stated a height; blanket ${metres} m default applied during selection`,
    ],
  },
});

const heightsConflict = (a: number, b: number): boolean =>
  Math.abs(a - b) > Math.max(HEIGHT_CONFLICT_ABS_M, HEIGHT_CONFLICT_REL * Math.max(a, b));

const withIssue = (q: DataQualityResult, issue: DataQualityIssue): DataQualityResult =>
  q.issues.includes(issue) ? q : { ...q, issues: [...q.issues, issue] };

function selectOne(
  members: readonly BuildingCandidate[],
  footprints: ReadonlyMap<string, MetricFootprint>,
  options: ConflateOptions,
): { building: BuildingObstacle; conflicts: readonly SourceConflict[] } {
  const trust = options.providerTrust ?? DEFAULT_PROVIDER_TRUST;
  // Fixed member order for every selection and every recorded alternative list.
  const ordered = [...members].sort((a, b) => (a.candidateId < b.candidateId ? -1 : 1));
  const conflicts: SourceConflict[] = [];

  // --- footprint: best stated geometry quality, then trust, then id ----------
  const footprintPick = bestBy(
    ordered,
    (c) => c.footprintQuality,
    (q) => LEVEL_RANK[q.level],
    trust,
  )!;
  const winner = footprintPick.candidate;

  const footprintAlternatives = ordered
    .filter((c) => c !== winner)
    .filter((c) => {
      const a = footprints.get(winner.candidateId);
      const b = footprints.get(c.candidateId);
      return a !== undefined && b !== undefined && footprintIoU(a, b) < FOOTPRINT_AGREEMENT_IOU;
    });
  if (footprintAlternatives.length > 0) {
    conflicts.push({
      field: "footprint",
      reason: `footprints overlap by less than ${FOOTPRINT_AGREEMENT_IOU}; kept the highest-quality geometry (${winner.footprintQuality.level}) from ${winner.source.provider}`,
      selected: winner.source,
      alternatives: footprintAlternatives.map((c) => ({
        source: c.source,
        value: `${c.footprintQuality.level} footprint`,
      })),
    });
  }

  // --- height: best METHOD, then trust, then id -----------------------------
  const stated = ordered.filter((c) => c.height !== undefined);
  const heightPick = bestBy(ordered, (c) => c.height, (h) => HEIGHT_METHOD_RANK[h.method], trust);
  let height =
    heightPick?.value ??
    fallbackHeight(ordered, options.defaultBuildingHeightMetres ?? DEFAULT_BUILDING_HEIGHT_M);
  const heightOwner = heightPick?.candidate ?? winner;

  const heightAlternatives = stated.filter(
    (c) => c !== heightOwner && heightsConflict(c.height!.value, height.value),
  );
  if (heightAlternatives.length > 0) {
    const bestRank = HEIGHT_METHOD_RANK[height.method];
    const tied = heightAlternatives.some((c) => HEIGHT_METHOD_RANK[c.height!.method] === bestRank);
    conflicts.push({
      field: "height",
      reason: tied
        ? `providers disagree at the same method rank (${height.method}); resolved by provider trust order then candidate id, value NOT averaged`
        : `kept the better-evidenced method ${height.method} over ${heightAlternatives
            .map((c) => c.height!.method)
            .join(", ")}`,
      selected: heightOwner.source,
      alternatives: heightAlternatives.map((c) => ({
        source: c.source,
        value: `${c.height!.value} m (${c.height!.method})`,
      })),
    });
    // The selected value is still the best available, but the disagreement is
    // itself a quality signal and must travel with it.
    height = { ...height, quality: withIssue(height.quality, "provider-conflict") };
  }

  // --- roof: a known shape beats an unknown one, then quality, then trust ----
  const roofPick = bestBy(
    ordered,
    (c) => c.roof,
    (r) => LEVEL_RANK[r.quality.level] * 2 + (r.shape === "unknown" ? 0 : 1),
    trust,
  );
  const roof: RoofResult | undefined = roofPick?.value;

  const baseHeight = heightOwner.baseHeight;
  const roofHeight = baseHeight + height.value;

  const building: BuildingObstacle = {
    id: winner.candidateId,
    footprint: winner.footprint,
    baseHeight,
    roofHeight,
    heightQuality: METHOD_TO_LEGACY[height.method],
    source: { provider: winner.source.provider, sourceId: winner.source.sourceId ?? winner.candidateId },
    heightMethod: height.method,
    quality: {
      footprint: winner.footprintQuality,
      height: height.quality,
      ...(roof === undefined ? {} : { roof: roof.quality }),
    },
    ...(roof === undefined ? {} : { roof }),
    ...(conflicts.length === 0 ? {} : { conflicts }),
    mergedFrom: mergeSources(ordered),
  };
  return { building, conflicts };
}

// ---------------------------------------------------------------------------

/**
 * `height.value` is the height ABOVE `baseHeight` (the prism's extent), not an
 * absolute roof elevation: every provider in this repo reports it that way and
 * `roofHeight = baseHeight + value` is applied once, here.
 */
export function conflateBuildings(
  origin: SceneOrigin,
  input: readonly BuildingCandidate[],
  options: ConflateOptions = {},
): ConflateResult {
  const candidates = [...input].sort((a, b) => (a.candidateId < b.candidateId ? -1 : 1));

  const footprints = new Map<string, MetricFootprint>();
  for (const c of candidates) footprints.set(c.candidateId, toMetricFootprint(origin, c.footprint));

  const indexBySource = new Map<string, number>();
  candidates.forEach((c, i) => {
    if (c.source.sourceId !== undefined) indexBySource.set(sourceKey(c.source), i);
  });

  const sets = new DisjointSet(candidates.length);
  let crossReferenceMatches = 0;
  let geometryMatches = 0;

  // Pass 1: trusted identifiers. A provider that names another provider's id
  // for the same feature is stronger evidence than any amount of overlap.
  candidates.forEach((c, i) => {
    for (const ref of c.crossRefs ?? []) {
      const j = indexBySource.get(`${ref.provider}:${ref.sourceId}`);
      if (j === undefined || j === i) continue;
      if (!mayMergeGeometrically(c, candidates[j]!)) continue;
      if (sets.union(i, j)) crossReferenceMatches++;
    }
  });

  // Pass 2: geometry. O(n^2) with a bounding-box reject first.
  for (let i = 0; i < candidates.length; i++) {
    for (let j = i + 1; j < candidates.length; j++) {
      const a = candidates[i]!;
      const b = candidates[j]!;
      if (!mayMergeGeometrically(a, b)) continue;
      if (sets.find(i) === sets.find(j)) continue;
      const fa = footprints.get(a.candidateId)!;
      const fb = footprints.get(b.candidateId)!;
      if (boundsDisjoint(fa, fb)) continue;
      if (centroidDistanceMetres(fa, fb) > MAX_MERGE_CENTROID_M) continue;
      if (footprintIoU(fa, fb) < MIN_MERGE_IOU) continue;
      if (sets.union(i, j)) geometryMatches++;
    }
  }

  const byRoot = new Map<number, BuildingCandidate[]>();
  candidates.forEach((c, i) => {
    const root = sets.find(i);
    const bucket = byRoot.get(root);
    if (bucket === undefined) byRoot.set(root, [c]);
    else bucket.push(c);
  });

  const buildings: BuildingObstacle[] = [];
  const groups: CandidateGroup[] = [];
  const heightByMethod: Record<HeightMethod, number> = { ...ZERO_BY_METHOD };
  let conflictCount = 0;
  let dedupMatches = 0;

  // Roots ascend, and candidates were sorted, so the output order is fixed.
  for (const root of [...byRoot.keys()].sort((a, b) => a - b)) {
    const members = byRoot.get(root)!;
    if (members.length > 1) dedupMatches += members.length - 1;
    const { building, conflicts } = selectOne(members, footprints, options);
    buildings.push(building);
    groups.push({
      id: building.id,
      members,
      matchedBy: members.length === 1 ? "single" : tiedByCrossRef(members) ? "cross-reference" : "geometry",
    });
    heightByMethod[building.heightMethod ?? "fallback-constant"]++;
    conflictCount += conflicts.length;
  }

  return {
    buildings,
    groups,
    metrics: {
      candidateCount: candidates.length,
      buildingCount: buildings.length,
      dedupMatches,
      crossReferenceMatches,
      geometryMatches,
      conflicts: conflictCount,
      heightByMethod,
    },
  };
}
