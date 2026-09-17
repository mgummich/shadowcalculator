# Task Contract

Use this shape for substantial root/subagent work. Omit fields that add no signal.

```text
ID: <stable task id>
Goal: <one outcome>
Role: INVESTIGATOR | BUILDER | INTEGRATOR | CRITIC
Model/effort: <Sonnet LOW|MEDIUM|HIGH or Opus critique>
Owned paths: <exact files/folders; no overlapping writers>
Read first: <minimum source/tests/canonical excerpts>
Contract: <behavior/invariants that must remain true>
Verify: <exact narrow command(s)>
Done when: <observable completion condition>
Return: STATUS | FILES | EVIDENCE | RISKS
```

## Investigator return

```text
FACTS
FILES
CONTRACT
RISKS
RECOMMENDATION
```

No implementation unless explicitly assigned builder ownership.

## Builder return

```text
STATUS
FILES
TESTS
RISKS
```

No broad repo summary. Report exact failures/results; preserve numerical values and paths.
