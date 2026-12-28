# OpenSun

Open-source solar, 3D shadow, Sky View Factor (`SVF`), Global Tilted Irradiance (`GTI`), PV yield,
and 2D spatial solar heatmap analysis in the browser, implemented in pure Rust + WebAssembly
(`wasm32-unknown-unknown`) with optional WebGPU compute acceleration validated against the
deterministic Rust CPU reference engine. Navigate anywhere, load real terrain and buildings (or
import local CityJSON in WGS84 or UTM/ETRS89 + Overture GeoJSON files), pick a date, time, and
receiving surface orientation (ground, vertical facade, or tilted roof), and inspect direct-sun
hours, clear-sky `DNI`/`GTI`, `SVF`, annual `kWh/kWp` PV yield, and accessible 2D spatial heatmaps.

Live demo: https://mgummich.github.io/shadowcalculator/

Apache-2.0. The deterministic Rust CPU reference engine is authoritative; every answer is
reproducible in tests and carries its data provenance and modelling assumptions.

- Rules for contributors and agents: [AGENTS.md](AGENTS.md)
- Architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- World model & data-quality contracts: [docs/DATA_MODEL.md](docs/DATA_MODEL.md)
- Scientific validation & tolerances: [docs/SCIENTIFIC_VALIDATION.md](docs/SCIENTIFIC_VALIDATION.md)
- Current execution state: [STATE.md](STATE.md)
- Licensing policy: [docs/LICENSING.md](docs/LICENSING.md)
- Security policy: [SECURITY.md](SECURITY.md)

## Development

```sh
npm install
cargo xtask verify
npm run test:e2e
npm run dev
```
