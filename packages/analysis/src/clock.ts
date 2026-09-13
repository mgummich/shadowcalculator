/** Monotonic-ish timer for `timingsMs`. One place for the environment choice. */
export function now(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}
