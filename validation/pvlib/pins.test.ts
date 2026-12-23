/**
 * Enforces what CAN be enforced without the pinned Python environment.
 *
 * `spa-tables.ts` and `reference.json` are both generated with pvlib-python (see
 * docs/SCIENTIFIC_VALIDATION.md), and a different pvlib release would silently change
 * both. Three guards, in order of strength:
 *
 * 1. The coefficient tables' VALUES are pinned numerically by `reference.test.ts`: it
 *    compares @opensun/solar against pvlib's 629 reference cases at 5e-4 deg, so any
 *    coefficient change large enough to affect a result fails there. That is the real
 *    enforcement, and it needs no Python.
 * 2. The versions RECORDED in `reference.json` must equal the versions PINNED in
 *    `requirements.txt`, so a reference regenerated under a different environment cannot
 *    pass unnoticed.
 * 3. The table set must be exactly what `dump_tables.py` writes, every row a finite
 *    3-tuple, and the first L0 term must be the published value — so a table cannot be
 *    dropped, renamed or truncated by hand.
 *
 * Byte-identity with a fresh `dump_tables.py` run needs the pinned pvlib and is therefore
 * NOT checked here; the suite has no Python environment. Guard 1 is what makes that gap
 * tolerable: a byte change that matters cannot hide behind it.
 */
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import * as tables from "../../packages/solar/src/spa-tables.js";

const read = (name: string): string => readFileSync(fileURLToPath(new URL(name, import.meta.url)), "utf8");

/** Exact pins from requirements.txt: `name==version`, comments and blanks ignored. */
function pins(): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of read("./requirements.txt").split("\n")) {
    const m = /^([A-Za-z0-9_.-]+)==(\S+)$/.exec(line.trim());
    if (m !== null) out[m[1] as string] = m[2] as string;
  }
  return out;
}

/** Every table name dump_tables.py writes — the loop list plus the explicit appends. */
function generatedTableNames(): string[] {
  const source = read("./dump_tables.py");
  const names = new Set<string>();
  for (const m of source.matchAll(/export const ([A-Za-z0-9_]+)/g)) names.add(m[1] as string);
  const list = /for name in \[([^\]]+)\]/.exec(source);
  if (list !== null) for (const m of (list[1] as string).matchAll(/"([A-Za-z0-9]+)"/g)) names.add(m[1] as string);
  if (names.size === 0) throw new Error("dump_tables.py: no table names found");
  return [...names];
}

describe("pvlib pin (what is enforceable without Python)", () => {
  it("reference.json records exactly the versions requirements.txt pins", () => {
    const pinned = pins();
    const ref = JSON.parse(read("./reference.json")) as { pvlib_version: string; pandas_version: string };
    expect(pinned["pvlib"], "requirements.txt must pin pvlib").toBeDefined();
    expect(ref.pvlib_version).toBe(pinned["pvlib"]);
    expect(ref.pandas_version).toBe(pinned["pandas"]);
  });

  it("spa-tables.ts exports exactly the tables the generator writes", () => {
    const written = generatedTableNames();
    expect(written.length).toBeGreaterThan(0);
    expect(Object.keys(tables).sort()).toEqual([...written].sort());
  });

  it("every table row is a finite tuple of the generator's arity, and the dominant L0 term is the published one", () => {
    // Reda & Andreas, NREL/TP-560-34302, Table A4.2 L0 first row: the Earth's mean-longitude
    // term. A truncated or shifted table fails here before it can reach the reference test.
    expect(tables.L0[0]).toEqual([175347046.0, 0.0, 0.0]);
    // The 1980 IAU nutation tables are 5- and 4-tuples; the VSOP87 periodic terms are triples.
    expect(tables.NUTATION_YTERMS[0]?.length).toBe(5);
    expect(tables.NUTATION_ABCD[0]?.length).toBe(4);

    for (const name of generatedTableNames()) {
      const rows = (tables as unknown as Record<string, readonly (readonly number[])[]>)[name];
      expect(rows, `${name} is exported`).toBeDefined();
      expect(rows!.length, `${name} is not empty`).toBeGreaterThan(0);
      const arity = rows![0]!.length;
      expect([3, 4, 5], `${name} arity ${arity}`).toContain(arity);
      for (const row of rows!) {
        expect(row.length, `${name} row arity is uniform`).toBe(arity);
        for (const v of row) expect(Number.isFinite(v), `${name} has a finite value`).toBe(true);
      }
    }
  });
});
