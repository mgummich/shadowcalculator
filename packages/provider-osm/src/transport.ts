// Overpass transport. Thin on purpose: build a query, POST it, classify the
// failure. All parsing lives in parse.ts; this module never inspects features.

import { err, ok, type Result } from "@opensun/data-model";
import { PROVIDER } from "./parse.js";

export const DEFAULT_ENDPOINT = "https://overpass-api.de/api/interpreter";

/** WGS84 degrees. */
export interface BBox {
  south: number;
  west: number;
  north: number;
  east: number;
}

export interface OverpassRequest {
  bbox: BBox;
  /** Injected so callers (and tests) control the network. */
  fetchImpl: typeof fetch;
  endpoint?: string;
  /** Overpass server-side budget. Default 30 s. The client waits longer (see below). */
  timeoutMs?: number;
}

/**
 * Headroom between the server budget and the client abort deadline. Without it
 * the client always aborts first and Overpass's own timeout `remark` — a far
 * better diagnostic than "timed out" — could never reach the caller.
 */
const CLIENT_HEADROOM_MS = 5_000;

const unavailable = <T>(detail: string): Result<T> =>
  err({ kind: "provider-unavailable", detail, provider: PROVIDER });

/** Buildings + vegetation in one pass; `out body; >; out skel qt;` gives member nodes/ways. */
export function buildQuery(bbox: BBox, timeoutSeconds = 30): string {
  const b = `${bbox.south},${bbox.west},${bbox.north},${bbox.east}`;
  return [
    `[out:json][timeout:${Math.ceil(timeoutSeconds)}];`,
    "(",
    `  way["building"](${b});`,
    `  relation["building"](${b});`,
    `  way["building:part"](${b});`,
    `  node["natural"="tree"](${b});`,
    `  way["natural"="tree_row"](${b});`,
    `  way["barrier"="hedge"](${b});`,
    `  way["natural"="wood"](${b});`,
    `  relation["natural"="wood"](${b});`,
    `  way["landuse"="forest"](${b});`,
    `  relation["landuse"="forest"](${b});`,
    ");",
    "out body;",
    ">;",
    "out skel qt;",
  ].join("\n");
}

const validBBox = (b: BBox): string | undefined => {
  for (const [k, v] of Object.entries(b))
    if (!Number.isFinite(v)) return `bbox.${k} is not finite`;
  if (b.south < -90 || b.north > 90 || b.south >= b.north) return "bbox latitudes out of order or range";
  if (b.west < -180 || b.east > 180 || b.west >= b.east) return "bbox longitudes out of order or range";
  return undefined;
};

/**
 * POST the query and return the decoded JSON body, unparsed.
 * No retry/backoff: Overpass rate limits are per-slot and seconds-to-minutes long,
 * so a retry loop here would just hold the caller hostage — the caller decides.
 */
export async function fetchOverpass(request: OverpassRequest): Promise<Result<unknown>> {
  const bboxError = validBBox(request.bbox);
  if (bboxError !== undefined) return err({ kind: "malformed-input", detail: bboxError });

  const serverTimeoutMs = request.timeoutMs ?? 30_000;
  const clientTimeoutMs = serverTimeoutMs + CLIENT_HEADROOM_MS;
  const query = buildQuery(request.bbox, serverTimeoutMs / 1000);

  let response: Response;
  try {
    response = await request.fetchImpl(request.endpoint ?? DEFAULT_ENDPOINT, {
      method: "POST",
      headers: { "Content-Type": "text/plain;charset=UTF-8" },
      body: query,
      signal: AbortSignal.timeout(clientTimeoutMs),
    });
  } catch (cause) {
    const name = cause instanceof Error ? cause.name : "";
    const detail =
      name === "TimeoutError" || name === "AbortError"
        ? `Overpass request timed out after ${clientTimeoutMs} ms`
        : `Overpass request failed: ${cause instanceof Error ? cause.message : String(cause)}`;
    return unavailable(detail);
  }

  // The body is the only diagnostic Overpass gives for a query error (HTTP 400),
  // and Retry-After is the one thing a caller needs to schedule its own retry.
  let text: string;
  try {
    text = await response.text();
  } catch (cause) {
    return unavailable(
      `Overpass response body could not be read: ${cause instanceof Error ? cause.message : String(cause)}`,
    );
  }
  const excerpt = text.trim().slice(0, 200);

  if (response.status === 429 || response.status === 504) {
    const retryAfter = response.headers.get("Retry-After");
    return unavailable(
      `Overpass rate limited or overloaded (HTTP ${response.status}` +
        `${retryAfter === null ? "" : `, Retry-After: ${retryAfter}`}): ${excerpt}`,
    );
  }
  if (!response.ok) return unavailable(`Overpass returned HTTP ${response.status}: ${excerpt}`);

  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    return unavailable(`Overpass returned a non-JSON body: ${excerpt}`);
  }

  // Overpass reports query/server errors in a 200 response as `remark`.
  const remark =
    typeof body === "object" && body !== null ? (body as Record<string, unknown>)["remark"] : undefined;
  if (typeof remark === "string" && remark.length > 0) return unavailable(`Overpass remark: ${remark}`);

  return ok(body);
}
