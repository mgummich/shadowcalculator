import { describe, expect, it } from "vitest";
import { buildQuery, fetchOverpass, type BBox } from "./transport.js";

const bbox: BBox = { south: 52.5, west: 13.4, north: 52.51, east: 13.41 };

const stub = (init: () => Promise<Response> | Response): typeof fetch =>
  (async () => init()) as unknown as typeof fetch;

const respond = (body: string, status = 200): Response =>
  new Response(body, { status, headers: { "Content-Type": "application/json" } });

describe("buildQuery", () => {
  it("asks for buildings and vegetation in the bbox with a timeout budget", () => {
    const q = buildQuery(bbox, 25);
    expect(q).toContain("[out:json][timeout:25]");
    expect(q).toContain("52.5,13.4,52.51,13.41");
    expect(q).toContain('way["building"]');
    expect(q).toContain('node["natural"="tree"]');
    expect(q).toContain(">;"); // member nodes for ways/relations
  });
});

describe("fetchOverpass", () => {
  it("POSTs the query and returns the decoded body", async () => {
    let seen: { url: string; body: string } | undefined;
    const fetchImpl = (async (url: string, init: RequestInit) => {
      seen = { url, body: String(init.body) };
      return respond('{"elements":[]}');
    }) as unknown as typeof fetch;

    const r = await fetchOverpass({ bbox, fetchImpl, endpoint: "https://example.test/api" });
    expect(r.ok && r.value).toEqual({ elements: [] });
    expect(seen?.url).toBe("https://example.test/api");
    expect(seen?.body).toContain("[out:json]");
  });

  it("rejects an invalid bbox before touching the network", async () => {
    const r = await fetchOverpass({
      bbox: { south: 52.6, west: 13.4, north: 52.5, east: 13.41 },
      fetchImpl: stub(() => {
        throw new Error("must not be called");
      }),
    });
    expect(r.ok).toBe(false);
    expect(!r.ok && r.failure.kind).toBe("malformed-input");
  });

  it("maps an HTTP error to provider-unavailable", async () => {
    const r = await fetchOverpass({ bbox, fetchImpl: stub(() => respond("nope", 500)) });
    expect(!r.ok && r.failure).toMatchObject({ kind: "provider-unavailable", provider: "osm" });
    expect(!r.ok && r.failure.detail).toContain("500");
  });

  it("keeps the error body for a query error (HTTP 400)", async () => {
    const r = await fetchOverpass({
      bbox,
      fetchImpl: stub(() => respond("line 3: parse error: ')' expected", 400)),
    });
    expect(!r.ok && r.failure.detail).toContain("parse error");
  });

  it("names rate limiting explicitly and passes Retry-After through", async () => {
    const r = await fetchOverpass({
      bbox,
      fetchImpl: stub(() => new Response("slow down", { status: 429, headers: { "Retry-After": "17" } })),
    });
    expect(!r.ok && r.failure.detail).toContain("rate limited");
    expect(!r.ok && r.failure.detail).toContain("Retry-After: 17");
  });

  it("returns a Result when the body read fails mid-response", async () => {
    const broken = {
      ok: true,
      status: 200,
      headers: new Headers(),
      text: () => Promise.reject(new Error("connection reset")),
    } as unknown as Response;
    const r = await fetchOverpass({ bbox, fetchImpl: stub(() => broken) });
    expect(!r.ok && r.failure.kind).toBe("provider-unavailable");
    expect(!r.ok && r.failure.detail).toContain("connection reset");
  });

  it("gives the client deadline headroom over the server budget", async () => {
    const r = await fetchOverpass({
      bbox,
      timeoutMs: 30_000,
      fetchImpl: stub((): Response => {
        const e = new Error("aborted");
        e.name = "TimeoutError";
        throw e;
      }),
    });
    // server budget 30 s, client waits 35 s, so an Overpass `remark` can still arrive
    expect(!r.ok && r.failure.detail).toContain("35000 ms");
  });

  it("maps a non-JSON body to provider-unavailable", async () => {
    const r = await fetchOverpass({ bbox, fetchImpl: stub(() => respond("<html>error</html>")) });
    expect(!r.ok && r.failure.kind).toBe("provider-unavailable");
    expect(!r.ok && r.failure.detail).toContain("non-JSON");
  });

  it("surfaces an Overpass remark returned with HTTP 200", async () => {
    const body = '{"elements":[],"remark":"runtime error: Query timed out"}';
    const r = await fetchOverpass({ bbox, fetchImpl: stub(() => respond(body)) });
    expect(!r.ok && r.failure.detail).toContain("Query timed out");
  });

  it("maps a timeout/abort to provider-unavailable", async () => {
    const r = await fetchOverpass({
      bbox,
      timeoutMs: 5,
      fetchImpl: stub(() => {
        const e = new Error("aborted");
        e.name = "TimeoutError";
        throw e;
      }),
    });
    expect(!r.ok && r.failure.kind).toBe("provider-unavailable");
    expect(!r.ok && r.failure.detail).toContain("timed out");
  });

  it("maps a network failure to provider-unavailable", async () => {
    const r = await fetchOverpass({
      bbox,
      fetchImpl: stub(() => {
        throw new TypeError("fetch failed");
      }),
    });
    expect(!r.ok && r.failure.detail).toContain("fetch failed");
  });
});
