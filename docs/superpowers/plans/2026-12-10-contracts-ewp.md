# Contracts and EWP Implementation Plan
DRAFT - tasks being written

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Freeze the public HTTP contract (OpenAPI snapshot and recorded HTTP goldens), define Engine Worker Protocol v1 (written spec plus JSON Schema), and build the tools that judge every later phase against them: `omlx-ewp`, `omlx-conform`, `omlx/worker/ewp_host.py`, the golden recorder and the tiny model builder. Exit criteria E2 (library level) and E7 of the design spec.

## Task list

1. EWP v1 spec, JSON Schema, wire types and SSE parser (`omlx-ewp`)
2. EWP server helpers and Unix-socket client with drop-to-abort
3. Fake EWP host
4. `omlx-conform` golden format, volatile-field masks and the semantic comparator
5. `omlx-conform` replayer, EWP conformance suite and the CLI
6. Tiny model builder
7. Golden HTTP recorder plugin, Unix-socket server and the OpenAPI snapshot
8. `ewp_host.py`: the EWP router around the unchanged `EnginePool`
9. Recorded HTTP goldens, masks and the E2 replay
10. Exit check (E2, E7)
