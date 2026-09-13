import { expect, test } from "@playwright/test";
import { runScenario } from "./harness";

const MUNICH = { lat: 48.1372, lon: 11.5756, zoom: 5 };

test("boot", async ({ page }) => {
  const d = await runScenario(page, "boot", { t: "2026-06-21T10:00:00Z", ...MUNICH });
  expect(d.map.loaded).toBe(true);
  expect(d.map.attribution, "basemap attribution must be visible").toContain("MapLibre");
  expect(d.fps?.frames ?? 0).toBeGreaterThan(0);
  expect(d.state.timestampUtc).toBe("2026-06-21T10:00:00.000Z");
});

test("datetime-change", async ({ page }) => {
  const d = await runScenario(page, "datetime-change", { t: "2026-06-21T10:00:00Z", ...MUNICH }, async (p) => {
    await p.getByTestId("datetime").fill("2026-12-21T15:30");
    await expect(p.getByTestId("sun")).toBeVisible();
  });
  expect(d.state.timestampUtc).toBe("2026-12-21T15:30:00.000Z");
  // No science wired yet: the seam must report unknown rather than a fake angle.
  expect(d.sun).toBeNull();
  expect(d.reasons["sun"]).toBeTruthy();
});
