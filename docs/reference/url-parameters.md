# URL Parameters Reference

OpenSun reads its initial state from the URL query string (`crates/opensun-web/src/params.rs`) so every visual or scientific run is reproducible and shareable via permalink.

| Parameter | Type | Valid Range | Default | Description |
| --- | --- | --- | --- | --- |
| `t` | ISO-8601 instant with explicit offset (`Z` or `±HH:MM`) | Parseable Gregorian instant | Current UTC wall clock | Frozen UTC instant rendered and analyzed on boot |
| `lat` | WGS84 latitude (degrees) | `[-90, 90]` | `48.1372` | Initial map centre latitude |
| `lon` | WGS84 longitude (degrees) | `[-180, 180]` | `11.5756` | Initial map centre longitude |
| `zoom` | Map zoom level | `[0, 24]` | `4` | Initial MapLibre camera zoom |
| `scene` | Bundled verification scene ID | `solar`, `buildings`, `terrain`, `shadows`, `exposure`, `quality` | None | Loads a deterministic in-memory synthetic scene (`crates/opensun-web/src/verify_scenes.rs`) |

## Validation Policy

Out-of-range, non-decimal, duplicate, or offset-less query parameters are **rejected, never silently clamped**. Rejected parameters fall back to their documented default while surfacing explicit human-readable diagnostics in `[data-testid="param-errors"]` and `window.__opensun.collect().paramErrors`.
