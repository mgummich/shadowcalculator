import { expect, test } from "@playwright/test";
import { runScenario } from "./harness";

// A common small-phone viewport width, below the overlay panel's own `min(380px, ...)`
// cap, so this genuinely exercises the narrow-viewport clamp rather than never hitting it.
test.use({ viewport: { width: 360, height: 640 } });

test("360px viewport: no horizontal overflow, controls reachable, status carries text not just colour", async ({
  page,
}) => {
  await runScenario(page, "accessibility-360", { t: "2026-06-21T10:00:00Z", scene: "exposure" });

  const overflow = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    clientWidth: document.documentElement.clientWidth,
  }));
  expect(
    overflow.scrollWidth,
    `document scrollWidth (${overflow.scrollWidth}) must not exceed clientWidth (${overflow.clientWidth})`,
  ).toBeLessThanOrEqual(overflow.clientWidth);

  // Reachable = actually visible and enabled at this viewport, not merely present in the DOM.
  for (const testId of ["datetime", "time-slider", "obs-lat", "obs-lon", "set-point"] as const) {
    await expect(page.getByTestId(testId), testId).toBeVisible();
    await expect(page.getByTestId(testId), testId).toBeEnabled();
  }

  // The sunny/shaded status must be legible from its accessible text content alone —
  // a colour-only signal would fail this even if it renders fine visually.
  const statusText = await page.getByTestId("analysis-panel").innerText();
  expect(statusText).toMatch(/Sunny now|Shaded now/);
});
