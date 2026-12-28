/**
 * Independent WGS84 ECEF tangent-plane reference math for black-box E2E metric assertions.
 * Kept separate from the Rust/WASM application so E2E verifies shadow geometry against
 * an independent implementation rather than calling the app's own crate.
 */

export type LonLat = { readonly lon: number; readonly lat: number };
export type Enu2 = { readonly e: number; readonly n: number };

const A = 6_378_137;
const F = 1 / 298.257_223_563;
const B = A * (1 - F);
const E2 = F * (2 - F);
const EP2 = (A * A - B * B) / (B * B);
const DEG = Math.PI / 180;

function toEcef(latRad: number, lonRad: number) {
  const sinLat = Math.sin(latRad);
  const cosLat = Math.cos(latRad);
  const n = A / Math.sqrt(1 - E2 * sinLat * sinLat);
  const r = n * cosLat;
  return { x: r * Math.cos(lonRad), y: r * Math.sin(lonRad), z: n * (1 - E2) * sinLat };
}

export function lonLatToEnu(origin: LonLat, p: LonLat): Enu2 {
  const lat0 = origin.lat * DEG;
  const lon0 = origin.lon * DEG;
  const o = toEcef(lat0, lon0);
  const q = toEcef(p.lat * DEG, p.lon * DEG);
  const dx = q.x - o.x;
  const dy = q.y - o.y;
  const dz = q.z - o.z;
  const sinLat = Math.sin(lat0);
  const cosLat = Math.cos(lat0);
  const sinLon = Math.sin(lon0);
  const cosLon = Math.cos(lon0);
  return {
    e: -sinLon * dx + cosLon * dy,
    n: -sinLat * cosLon * dx - sinLat * sinLon * dy + cosLat * dz,
  };
}

export function enuToLonLat(origin: LonLat, enu: Enu2): LonLat {
  const lat0 = origin.lat * DEG;
  const lon0 = origin.lon * DEG;
  const o = toEcef(lat0, lon0);
  const sinLat = Math.sin(lat0);
  const cosLat = Math.cos(lat0);
  const sinLon = Math.sin(lon0);
  const cosLon = Math.cos(lon0);
  const x = o.x - sinLon * enu.e - sinLat * cosLon * enu.n;
  const y = o.y + cosLon * enu.e - sinLat * sinLon * enu.n;
  const z = o.z + cosLat * enu.n;
  const pr = Math.sqrt(x * x + y * y);
  const theta = Math.atan2(z * A, pr * B);
  const sinT = Math.sin(theta);
  const cosT = Math.cos(theta);
  const latRad = Math.atan2(z + EP2 * B * sinT ** 3, pr - E2 * A * cosT ** 3);
  const lonRad = Math.atan2(y, x);
  return { lon: lonRad / DEG, lat: latRad / DEG };
}
