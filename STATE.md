# OpenSun State

Status: bootstrapping
Phase: Wave 1
Wave: 1 (architecture, data-model, solar, geometry, verification harness, licensing)
Next action: run Wave 1 builders, then reviewers, then integrate.

## IDs
| ID | State | Owner | Files | Evidence |
| W1-DM | TODO | builder | packages/data-model | - |
| W1-SOL | TODO | builder | packages/solar, validation/pvlib | - |
| W1-GEO | TODO | builder | packages/geometry | - |
| W1-LIC | TODO | builder | docs/LICENSING.md, THIRD_PARTY_NOTICES.md | - |
| W1-VER | TODO | builder | apps/web shell + e2e harness | - |

## Baseline
Build: n/a
Types: n/a
Lint: none configured (deliberate)
Tests: n/a
E2E: n/a

## Validation
Solar: none
Visibility: none
Terrain: none
Exposure: none
GPU parity: n/a (no GPU path)

## Performance
FPS: unmeasured
Point: unmeasured
Exposure: unmeasured

## Blockers
- none

## Decisions
- npm workspaces + Vite + Vitest. No monorepo tool (nx/turbo) until measured need.
- No lint/prettier yet; tsc strict is the gate.
- Apache-2.0.

## Resume
- Repo bootstrapped: package.json workspaces, tsconfig.base.json, LICENSE, AGENTS.md.
