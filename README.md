# OpenSun

Open-source solar, shadow, and clear-sky irradiance analysis in the browser, implemented in
pure Rust + WebAssembly (`wasm32-unknown-unknown`). Navigate anywhere, load real terrain and
buildings (or import local CityJSON / Overture GeoJSON files), pick a date, time, and receiving
surface orientation (ground, vertical facade, or tilted roof), and ask: is this spot sunny now,
what is its clear-sky direct beam irradiance, when does the sun arrive, and how many direct-sun
hours and `kWh/m²` does it receive today and across the year?

Live demo: https://mgummich.github.io/shadowcalculator/

Apache-2.0. The deterministic Rust CPU reference engine is authoritative; every answer is
reproducible in tests and carries its data provenance and modelling assumptions.

- Rules for contributors and agents: [AGENTS.md](AGENTS.md)
- Architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- World model & Phase 2–4 contracts: [docs/DATA_MODEL.md](docs/DATA_MODEL.md)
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
