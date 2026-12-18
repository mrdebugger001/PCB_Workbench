# PCB Workbench diagnostic implementation

See the [WB-04 terminal mapping and WB-05 repair guide](REPAIRS.md) for the current repair scope. The [WB-02 scheduler and WB-03 desktop Agent guide](AGENT.md) describes the current native workflow. See the [18 December 2026 candidate review update](CANDIDATE_REVIEW.md) for WB-00 and WB-01. The earlier diagnostic work below was tested on 16 December 2026 with Rust 1.100.0, KiCad 10.0.8 and ngspice 47 on Linux.

## Available now

The original 13 MCP tools remain available. Four additional tools share their Rust implementation with CLI commands.

| MCP tool | Arguments | Result |
| --- | --- | --- |
| repair_open | path, revision, net, profile | Queued copy-only repair with source and candidate checks. |
| diagnose | path, revision, profile | Queued ERC, DRC and parity job. Use get_job and get_report. |
| explain_issue | path, issue_key | Original finding, freshness and a deterministic next inspection step. |
| compare_reports | base, candidate | New, resolved, persistent and ambiguous findings, with coverage and comparability. |

Paths for explanations and comparisons refer to report.json files under the configured MCP output root. Profiles are project and strict. Strict adds zone refill and all-track-errors to DRC. All ignored checks and exclusions are exposed. Any ignored check or exclusion prevents an otherwise passing strict report from clearing the design. Project profile preserves the existing policy.

```bash
./target/release/pcbworkbench diagnose fixtures/violations --profile strict --out /tmp/pcb-reports --json
./target/release/pcbworkbench mcp --stdio --root fixtures --out /tmp/pcb-mcp --jobs 1
```

Strict mode finds five active findings on the pinned violations fixture, including the hole-clearance error omitted by the previous DRC invocation. It can return violations alongside incomplete coverage. Inspect coverage even when the assessment is violated.

Simulation accepts two optional fields. component_bindings maps a deck resistor or capacitor name to an exact schematic component ID. The corresponding numeric values are checked before ngspice runs. expected_range_v maps an observed node to a voltage interval that every recorded sample must satisfy. Existing expected_last_v behavior remains available. A narrow transient spike between recorded samples can remain unobserved.

```json
{
  "component_bindings": {"R2": "<exact ID from query_project>"},
  "expected_range_v": {"out": [0.0, 3.0]}
}
```

These fields extend the existing simulation specification. All simulation replies explicitly state model_only and design_verified=false. Value binding does not establish pin topology, model fidelity or physical operation. Legacy specifications still run without bindings.

## Performance changes

- Engine capabilities reuse an executable-content keyed probe file without launching KiCad for its version on every warm query.
- Logical nets parse directly from bytes and use a bounded process-local cache. CLI and MCP query pagination shares the decoded rows. The cache holds at most four entries and 8 MiB of serialized row data. Actual allocation includes Rust container overhead.
- Cache keys include project, revision, engine and export identity. Files are checked for freshness before reuse. no-cache bypasses the decoded cache.
- Project loading releases the server's current-project mutex before blocking parsing.

On Atlas 64, 50 warm logical-net queries returned a median of 1.65 ms and inclusive p95 of 2.58 ms. The earlier local p95 was 131.22 ms. These measurements include the local Python MCP client and ten-row replies, and exclude IDE/model latency. External engine settings and shared-library changes remain outside the executable probe key. Clear the cache after changing the engine installation without replacing its executable.

## Verification completed

- 12 active Rust tests passed. One helper test remains intentionally ignored and is invoked by its parent cancellation test.
- Workspace check and Clippy with warnings denied passed, including the desktop crate.
- Release CLI built successfully.
- scripts/diagnostics_test.py passed with real KiCad and ngspice. It tests strict coverage, the added fault, explanations, report comparison, model value mismatch and MCP tool discovery/execution on temporary copies.
- Regression test detects an out-of-range sample even when the final sample passes.

## Remaining roadmap work

WB-04 and WB-05 cover indexed selection and a constrained repair. Further work includes the following areas.

| Area | Remaining work |
| --- | --- |
| Simulation binding | Match circuit topology, sources, loads and full pin mappings. Add reviewed semiconductor models and scenario generation. |
| Caching and scheduling | Cross-process resource coordination, persistent result reuse beyond batch and complete environment identity. |
| Data indexing | Extend the current anchor index to general shape intersections, multilayer connectivity and large-board scaling tests. |
| Rule packs | Board intent schema, 24 reviewed rules, datasheet provenance, explicit waivers and the 72-case rule suite. |
| Repairs | Extend independent verification beyond one straight track. Footprint changes still require manual review. |
| Clients and packaging | Test inside actual Codex and Antigravity IDE sessions and validate Windows packaging. |

Issue matching uses rule and native UUIDs. Recreated UUIDs can appear as resolved/new issues. Reports include comparability and coverage so an agent can inspect differences before accepting a candidate. Candidate copies retain a distinct project identity. Only a validated link to the originating revision allows comparison across those identities. Changing the check profile blocks comparison.

## Desktop diagnostic session

Run `python3 scripts/debug_session.py --session .workbench/debug-session` to launch the desktop and a local diagnostic client. The desktop publishes the path and revision only when a project opens or reloads. The client starts an MCP server restricted to that project's directory and runs strict diagnosis. It records progress and results in `status.json` under the session directory. Original project files are checked through isolated copies.

The session remains active until the desktop closes. It handles project switches and cancels an old pending diagnosis. The current integration checks saved, loaded state. Unsaved KiCad changes and staged Workbench additions require saving and opening the corresponding candidate. Diagnostic findings are available in the session report files and chat review, while the desktop Problems panel retains its existing manual-check workflow.
