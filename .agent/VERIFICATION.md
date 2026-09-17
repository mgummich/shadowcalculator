# Verification

Use the smallest sufficient gate while iterating; use the full relevant gate before handoff.

## Commands

- `npm run check:architecture` — package dependency direction + deep-import policy.
- `npm run typecheck` — TypeScript project checks.
- `npm test` — unit/reference tests.
- `npm run build` — production web build.
- `npm run verify` — architecture + typecheck + unit + build.
- `npm run test:e2e` — Playwright runtime/visual/scientific wiring checks.
- `npm run verify:full` — `verify` + E2E.

## Risk routing

| Change | Required before handoff |
| --- | --- |
| Pure TS/domain logic | targeted tests + `npm run typecheck` + architecture check |
| Scientific/numerical | targeted/reference tests + `npm run typecheck` + architecture check |
| Provider/parser | targeted tests incl. malformed/partial inputs + typecheck |
| Shared package API | callers/impact check + relevant tests + `npm run verify` |
| Web/UI | relevant tests + build + Playwright scenario/screenshot |
| E2E/harness | targeted Playwright + full scenario run when shared harness changes |
| Dependency/license | `npm run verify` + license/dependency audit |
| Performance claim | correctness gate + reproducible measurement; never infer from timing noise |
| Milestone | `npm run verify:full` + high-risk critic where warranted |

## Evidence rules

- Never claim VERIFIED without exact command/result evidence.
- A visual claim needs runtime/screenshot evidence.
- A scientific claim needs numerical/reference evidence.
- A performance claim needs a measurement with method and environment limitations.
- Do not weaken tests or tolerances to get green; fix the cause or document an independently justified contract change.
- Inspect the final diff for unrelated changes, dead exports/imports, stale TODOs and accidental API growth.
