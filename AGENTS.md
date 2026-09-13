# OpenSun Engineering Rules

## Priority

Build OpenSun with the smallest correct, scientifically valid, deterministic, verified changes.

Priority:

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
→ minimal code/dependencies/context
```

Do not add speculative architecture or future-proofing without a current need.

Every abstraction must remove more complexity than it introduces.

## Claude Models — Hard Rules

### Sonnet

**Sonnet performs ALL repository work.**

Includes:

* search/investigation;
* implementation/refactors;
* tests;
* build/typecheck/lint;
* runtime/browser checks;
* screenshots;
* profiling;
* provider/data work;
* dependency/license analysis;
* docs;
* integration;
* `STATE.md`;
* git/diff work.

Use lowest sufficient effort:

```text
LOW    narrow search/edit/docs/local tests
MEDIUM multi-file work/providers/geometry/integration
HIGH   architecture/science/GPU/hard bugs/cross-system work
```

Escalation:

```text
Sonnet LOW
→ Sonnet MEDIUM
→ Sonnet HIGH
→ Opus critique if needed
→ Sonnet implements
```

### Opus

**Opus is critique/reasoning only.**

Use for:

* architecture critique;
* scientific/numerical critique;
* difficult simplification decisions;
* state/data ownership review;
* CPU/GPU parity review;
* complex diff review;
* high-risk failure review;
* final milestone review.

Opus must never:

* edit files;
* write implementation;
* act as builder;
* perform routine repository work.

Opus returns only:

```text
PASS | FAIL
ranked defects
concise rationale
```

Sonnet implements valid findings.

### Fable

**Never use Fable. No exceptions.**

## Caveman — Hard Rule

**Caveman stays ON for the entire run and all agents.**

Applies to:

* root agent;
* investigators;
* builders;
* integrator;
* critics;
* handoffs;
* `STATE.md`;
* status/report output.

Compress communication, not reasoning quality.

Never reduce scientific rigor, verification depth, tests, critique quality, or numerical precision to save tokens.

Keep exact:

* code;
* commands;
* paths;
* errors;
* numbers;
* tolerances;
* API names;
* test results;
* license text.

Prefer facts over narration.

## Subagents — Hard Rule

Use subagents whenever work can be safely separated.

Roles:

```text
INVESTIGATOR = Sonnet
BUILDER      = Sonnet
INTEGRATOR   = Sonnet
CRITIC       = Opus
```

Root agent should orchestrate/integrate rather than hoard parallel work.

Rules:

* no overlapping write ownership;
* builders own isolated files/folders;
* shared/core files belong to Integrator;
* record ownership before fan-out;
* parallelize genuinely independent work;
* avoid ceremonial micro-agents;
* every agent needs a concrete deliverable.

Typical fan-out:

```text
solar
terrain
OSM/provider work
verification
UI
licensing
performance
scientific validation
```

## Architecture / Science Invariants

Science flows one way:

```text
provider data
→ validation
→ normalized world model
→ analysis
→ rendering/UI
```

Never derive scientific truth from:

* rendered pixels;
* camera visibility;
* React/UI state;
* visual approximations.

Use one authoritative normalized world model.

Internals:

```text
distance    metres
angles      radians
time        UTC
geo API     WGS84
geometry    local metric / ENU
```

CPU is the deterministic scientific reference.

GPU is acceleration only.

GPU must be validated against CPU within documented tolerances.

CPU fallback remains functional.

Terrain is a scientific occluder, not decoration.

Data provenance/quality must remain visible.

Never present inferred geometry as surveyed.

## Engineering Rules

Think narrowly. Change narrowly. Verify aggressively.

Before adding code:

1. search existing functionality;
2. inspect callers;
3. inspect relevant tests;
4. understand current contract;
5. implement smallest useful change;
6. delete obsolete code;
7. verify;
8. inspect diff;
9. simplify again.

Prefer:

```text
function
plain object
small cohesive module
discriminated union
direct dependency
```

Avoid without concrete need:

```text
manager
service
factory
registry
container
generic plugin system
DI framework
catch-all utility module
```

No `utils.ts`, `helpers.ts`, `common.ts`, or `misc.ts` dumping grounds.

Keep helpers local until genuine reuse exists.

Not all duplication deserves abstraction.

## State

Every mutable value needs one obvious owner.

Prefer:

```text
authoritative state
→ derived values
→ rendering
```

Avoid duplicate mutable representations and synchronization code.

Derived values stay derived unless measured performance justifies caching.

## Validation / Errors

Validate at trust boundaries:

* OSM/Overpass;
* DEM;
* Overture;
* CityJSON;
* GeoJSON/imports;
* URL/user input;
* persisted data;
* worker messages;
* external APIs.

After validation, avoid repeating identical checks internally.

Never silently swallow failures.

Classify intentionally:

```text
recoverable
malformed external input
transient provider failure
unsupported capability
scientific/data limitation
internal invariant failure
programming error
```

Never fabricate geometry/results as fallback.

WebGPU failure → CPU fallback where supported.

Impossible internal state → fail clearly.

## Performance

Measure before optimizing.

Do not add without demonstrated need:

* cache;
* spatial index;
* worker;
* memoization;
* object pool;
* batching;
* incremental invalidation;
* GPU compute.

Prefer simpler algorithms over clever machinery.

Never claim performance improvement without measurement.

## Dependencies / Licensing

Every dependency is permanent cost.

Before adding one, check:

1. existing code;
2. platform APIs;
3. complexity avoided;
4. maintenance;
5. bundle/runtime cost;
6. license;
7. dependency tree.

OpenSun original code: Apache-2.0 unless canonical docs say otherwise.

Rules:

```text
SunLife MIT        reuse/adapt with attribution
pvlib BSD          validation/reference allowed
SOLWEIG/UMEP GPL   never copy implementation into Apache core
unlicensed code    reference only; never copy
```

Software and geodata licensing are separate.

When licensing is unclear, do not copy implementation.

## Verification

`IMPLEMENTED != VERIFIED`.

Visual claim requires runtime/screenshot evidence.

Scientific claim requires numerical/reference evidence.

Performance claim requires measurements.

After each coherent change:

```text
targeted tests
typecheck
lint if relevant
runtime check if relevant
screenshot if visual
reference comparison if scientific
diff inspection
API-surface inspection
dead-reference check
```

Never claim verification without command/result evidence.

## Context / Token Discipline

Normal task context should be roughly:

```text
AGENTS.md
STATE.md relevant excerpt
relevant canonical doc excerpt
relevant source
relevant tests
```

Prefer:

```text
search > broad reading
symbol lookup > full file
call-site search > guessing
excerpt > full docs
diff > rereading edited files
targeted tests > full suite during iteration
canonical docs > repeated explanation
```

Do not:

* load entire repo by default;
* send whole docs to subagents;
* repeat architecture in prompts;
* retain verbose temporary reports;
* summarize obvious code;
* invent token usage;
* rely on conversation history.

Subagent prompt contains only:

```text
ID
goal
role/model/effort
owned files
minimum context
contract
verification command
required output format
```

## Durable Memory

`AGENTS.md` = permanent rules only.

`STATE.md` = authoritative execution state.

Conversation history is disposable.

`STATE.md` should contain only:

* phase/wave;
* IDs/status;
* ownership;
* baseline;
* verification evidence;
* scientific validation;
* performance facts;
* blockers;
* durable decisions;
* exact next action;
* minimal resume context.

No chain-of-thought or session diary.

## Canonical Docs

```text
AGENTS.md                     permanent rules
STATE.md                      execution state
docs/ARCHITECTURE.md          boundaries/invariants
docs/DATA_MODEL.md            normalized world model
docs/SCIENTIFIC_VALIDATION.md tolerances/reference methods
docs/LICENSING.md             software/data licenses
docs/DEVELOPMENT.md           commands/workflow
README.md                     concise intro/navigation
source + tests                implementation truth
```

Do not duplicate canonical rules across docs.

## Workflow

```text
read AGENTS.md + STATE.md
→ inspect minimal context
→ investigate
→ fan out independent work
→ implement minimally
→ verify immediately
→ critic where warranted
→ integrate
→ simplify
→ update STATE.md
→ context reset
```

For substantial work:

```text
Sonnet investigators
→ Sonnet builders
→ narrow verification
→ Opus critique where warranted
→ Sonnet fixes
→ Sonnet Integrator
→ integrated verification
```

Major milestone:

```text
Sonnet Integrator
→ full verification
→ Opus HIGH final critique
→ Sonnet fixes
→ repeat until PASS or proven external blocker
```

## Final Simplification

Before milestone completion, search for and remove:

* temporary wrappers;
* compatibility shims;
* unused exports/imports;
* duplicate helpers;
* speculative interfaces;
* stale TODOs;
* empty modules;
* abandoned optimization machinery;
* builder workarounds;
* obsolete docs.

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

Keep it concise.