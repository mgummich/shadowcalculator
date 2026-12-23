# OpenSun Engineering Rules

## Priority

```text
correctness
→ scientific validity
→ determinism
→ verification
→ simplicity
→ robustness
→ maintainability
→ measured performance
→ visual quality
→ minimal code/dependencies
```

Smallest correct change wins. No speculative architecture. Every abstraction must remove more complexity than it adds.

## Models — Hard Rules

**Sonnet does all repository work:** inspect/search, code, refactor, tests, build/typecheck/lint, runtime/browser checks, screenshots, profiling, provider/data work, dependency/license work, docs, integration, git/diff, `STATE.md`.

Use lowest sufficient effort:

```text
LOW    narrow/local work
MEDIUM multi-file/provider/geometry/integration
HIGH   architecture/science/GPU/hard bugs/cross-system
```

Escalation:

```text
Sonnet LOW → MEDIUM → HIGH → Opus critique if needed → Sonnet implements
```

**Opus = critique/reasoning only:** architecture, scientific/numerical review, simplification, ownership, CPU/GPU parity, complex diffs, high-risk/final review.

Opus never edits files, implements, acts as builder, or performs routine repo work.

Opus output:

```text
PASS | FAIL
ranked defects
concise rationale
```

**Never use Fable.**

## Caveman

Caveman stays ON for root, all subagents, handoffs, `STATE.md`, and reports.

Compress communication, not rigor. Keep code, commands, paths, errors, numbers, tolerances, APIs, test results, and license text exact.

## Subagents

Use subagents for safely separable work.

```text
INVESTIGATOR = Sonnet
BUILDER      = Sonnet
INTEGRATOR   = Sonnet
CRITIC       = Opus
```

Rules:

* root orchestrates/integrates;
* no overlapping writes;
* builders own isolated files/folders;
* Integrator owns shared/core files + `STATE.md`;
* record ownership before fan-out;
* parallelize independent work;
* no ceremonial micro-agents;
* one concrete deliverable per agent.

## Science / Architecture

```text
provider data
→ validate
→ normalized world model
→ analysis
→ rendering/UI
```

Never derive scientific truth from pixels, camera visibility, React/UI state, or visual approximations.

Use one authoritative normalized world model.

```text
distance  metres
angles    radians
time      UTC
geo API   WGS84
geometry  local metric / ENU
```

CPU = deterministic scientific reference.

GPU = acceleration only; validate against CPU within documented tolerance; CPU fallback remains functional.

Terrain is a scientific occluder.

Keep provenance/quality visible. Never present inferred geometry as surveyed.

## Engineering Scope

For implementation/refactoring:

```text
search
→ inspect callers/tests
→ understand contract
→ smallest useful change
→ delete obsolete code
→ inspect diff
→ simplify
```

Prefer functions, plain objects, cohesive modules, discriminated unions, direct dependencies.

Avoid without need: managers, services, factories, registries, containers, plugin frameworks, DI, generic wrappers.

No catch-all `utils.ts`, `helpers.ts`, `common.ts`, or `misc.ts`.

Keep helpers local until genuine reuse exists.

Do not refactor unrelated code. Update internal callers instead of preserving obsolete internal APIs.

## State

One owner per mutable value.

```text
authoritative state → derived values → rendering
```

Avoid duplicate mutable state/synchronization. Cache derived state only with measured benefit.

## Validation Ownership

Validate where untrusted/provider-specific data first enters.

Boundary owner handles:

```text
schema/shape
parsing
unit normalization
range checks
malformed-record rejection
conversion to trusted OpenSun types
```

Typical ownership:

```text
provider-osm       OSM/Overpass
provider-dem       DEM/tile data
provider-overture  Overture
provider-cityjson  CityJSON
import layer       user files/GeoJSON
router             URL/query input
persistence        stored data
worker boundary    worker messages
```

After normalization, do not revalidate the same external contract.

Core modules own internal invariants, not provider validation.

## Errors

Errors = failure to perform an operation correctly.

```text
malformed external input
provider/network failure
unsupported capability
parse/decode failure
internal invariant violation
programming error
```

Flow:

```text
detect
→ classify once
→ local cleanup
→ propagate structured error
→ recover at nearest contextual owner
→ surface if user-relevant
```

Never silently swallow, fabricate results, force low-level UI messaging, or make UI parse provider-specific failures.

Examples:

```text
bad OSM feature
→ reject/skip feature
→ structured issue
→ valid features continue

provider timeout
→ transient error
→ orchestration retry/fallback
→ degraded UI state

WebGPU failure
→ GPU error
→ CPU fallback

invalid normalized obstacle
→ invariant failure
→ fail clearly
```

Use domain-specific error types only when callers need distinct behavior. No generic error framework.

## Data Quality

Low-quality but usable data is not an error.

```ts
type DataQualityLevel =
  | "authoritative"
  | "explicit"
  | "derived"
  | "inferred"
  | "default"
  | "unknown";

type DataQualityIssue =
  | "missing-height"
  | "inferred-height"
  | "default-height"
  | "coarse-terrain"
  | "unknown-roof"
  | "incomplete-vegetation"
  | "stale-source"
  | "provider-conflict"
  | "approximate-transmission";

interface DataSourceRef {
  provider: string;
  sourceId?: string;
  dataset?: string;
  version?: string;
}

interface DataQualityResult {
  level: DataQualityLevel;
  issues: DataQualityIssue[];
  sources: DataSourceRef[];
  assumptions: string[];
}
```

Attach quality at the smallest meaningful level.

```ts
interface HeightResult {
  value: number;
  quality: DataQualityResult;
}

interface BuildingQuality {
  footprint: DataQualityResult;
  height: DataQualityResult;
  roof?: DataQualityResult;
}
```

Do not collapse independent quality dimensions into one score without need.

```text
valid but uncertain data
→ normalize
→ attach quality/provenance/assumptions
→ continue
→ expose relevant limitations
```

Never hide uncertainty, upgrade inferred data to authoritative, silently average conflicts, or treat `issues.length > 0` as failure.

If quality prevents a trustworthy result:

```ts
type AnalysisResult<T> =
  | { status: "ok"; value: T; quality: DataQualityResult }
  | { status: "limited"; value?: T; quality: DataQualityResult; reason: string };
```

`limited` is not an exception. Operational failures remain errors.

## Performance

Measure first.

Do not add cache/index/worker/memoization/pool/batching/incremental invalidation/GPU compute without demonstrated need.

Prefer simpler algorithms. Never claim gains without measurement.

## Dependencies / Licensing

Before adding a dependency, check existing code, platform APIs, complexity avoided, maintenance, runtime/bundle cost, license, dependency tree.

OpenSun original code: Apache-2.0 unless canonical docs say otherwise.

```text
SunLife MIT        reuse/adapt with attribution
pvlib BSD          validation/reference allowed
SOLWEIG/UMEP GPL   no implementation copied into Apache core
unlicensed code    reference only; never copy
```

Software and geodata licensing are separate. Unclear license → do not copy.

## Verification

`IMPLEMENTED != VERIFIED`.

Choose the smallest sufficient gate:

```text
local       → targeted tests/checks
subsystem   → subsystem suite + relevant runtime/reference checks
integration → integrated checks + relevant E2E
milestone   → full verification + Opus HIGH final critique
```

Required evidence depends on what changed:

```text
logic/general  → tests/checks
visual/UI      → runtime + screenshot
scientific     → numerical/reference comparison
performance    → measurement
browser/E2E    → Playwright CLI
```

For mixed changes, satisfy each applicable evidence type once.

Browser verification is CLI-first. Use targeted files/projects/`--grep`, headless Chromium, concise reporters, and CLI-generated screenshots/traces.

During iteration, run targeted Playwright tests; inspect generated artifacts only when needed. Avoid UI mode, headed/manual browsing, verbose traces, and full E2E unless required for diagnosis.

Run broader/full E2E only when the gate requires it or broad changes justify it.

Never substitute unrelated unit tests for required runtime/scientific/browser evidence.

Never claim verification without command/result evidence.

## Context

Read only what the task requires:

```text
AGENTS.md
relevant STATE.md excerpt
relevant canonical docs
relevant source
relevant tests
```

Prefer targeted search, symbol/call-site lookup, excerpts, diffs, targeted tests.

Do not load the whole repo/docs by default or rely on conversation history.

Subagents receive only task-relevant context.

## Durable Memory

`AGENTS.md` = permanent rules.

`STATE.md` = authoritative execution state.

Conversation history is disposable.

`STATE.md` contains only: phase/wave, IDs/status, ownership, baseline, verification, scientific validation, performance, blockers, durable decisions, next action, minimal resume context.

No chain-of-thought/session diary.

## Canonical Docs

```text
AGENTS.md                     permanent rules
STATE.md                      execution state
docs/ARCHITECTURE.md          boundaries/invariants
docs/DATA_MODEL.md            world model
docs/SCIENTIFIC_VALIDATION.md tolerances/reference methods
docs/LICENSING.md             licenses/data obligations
docs/DEVELOPMENT.md           commands/workflow
README.md                     intro/navigation
source + tests                implementation truth
```

Do not duplicate canonical rules.

## Workflow

```text
read AGENTS.md + STATE.md
→ inspect
→ investigate
→ fan out
→ implement
→ verify
→ critic if warranted
→ integrate
→ simplify
→ update STATE.md
```

Substantial work:

```text
Sonnet investigators
→ Sonnet builders
→ Opus critique if warranted
→ Sonnet fixes
→ Sonnet Integrator
```

Milestone completion requires the milestone verification gate defined above.

## Final Simplification

Before milestone completion remove temporary wrappers, compatibility shims, dead imports/exports, duplicate helpers, speculative interfaces, stale TODOs, empty modules, abandoned optimization machinery, builder workarounds, obsolete docs.

Moving complexity between files is not simplification.

## Final Report

Report only:

```text
completed IDs
incomplete IDs + reason
materially changed files
verification/results
critic result if applicable
remaining known risk
```