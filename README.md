# OpenSun

Open-source solar and shadow analysis in the browser. Navigate anywhere, load real
terrain and buildings, pick a date and time, and ask: is this spot sunny now, when
does the sun arrive, how many direct-sun hours does it get today?

Live demo: https://mgummich.github.io/shadowcalculator/

Apache-2.0. CPU reference engine is authoritative; every answer is reproducible in
tests and carries its data provenance.

- Rules for contributors and agents: [AGENTS.md](AGENTS.md)
- Architecture: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- Current execution state: [STATE.md](STATE.md)
- Licensing policy: [docs/LICENSING.md](docs/LICENSING.md)

## Development

```sh
npm install
npm run typecheck
npm test
npm run dev
```
