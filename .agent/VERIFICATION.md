# Verification

Use the smallest sufficient gate while iterating; use the full relevant gate before handoff.
Canonical gate commands and local server flags live in [docs/DEVELOPMENT.md](../docs/DEVELOPMENT.md).

## Risk routing

| Change | Required before handoff |
| --- | --- |
| Pure Rust/domain logic | targeted `cargo test -p <crate>` + `clippy -D warnings` + architecture check |
| Scientific/numerical | targeted + `opensun-validation` reference/metamorphic tests + `clippy` + architecture check |
| Provider/parser | targeted tests incl. malformed/partial inputs + `opensun-validation` candidate invariants |
| Shared crate API | callers/impact check + relevant tests + `npm run verify` |
| Web/WASM UI | `opensun-web` unit tests + `cargo xtask build-web` + Playwright scenario/screenshot |
| E2E/harness | `tsc -p e2e` + targeted Playwright + full scenario run when shared harness changes |
| Dependency/license | `cargo xtask check-licenses --write` + `npm audit` + `npm run verify` |
| Performance claim | correctness gate + reproducible measurement; never infer from timing noise |
| Milestone | `npm run verify:full` + independent Critic review |

## Evidence rules

- Never claim VERIFIED without exact command/result evidence.
- A visual claim needs runtime + inspected screenshot evidence.
- A scientific claim needs numerical/reference evidence.
- A performance claim needs a measurement with method and environment limitations.
- Do not weaken tests or tolerances to get green; fix the cause or document an independently justified contract change.
- Inspect the final diff for unrelated changes, dead exports/imports, stale TODOs and accidental API growth.
