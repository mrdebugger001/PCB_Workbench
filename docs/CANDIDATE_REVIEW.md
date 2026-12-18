# Candidate review on the existing PCB Workbench flow

18 December 2026 · WB-00 and WB-01 · Linux

**Check copy** now runs the same KiCad policy on the saved project and the candidate. The Problems panel shows comparable finding counts or directs the reviewer to the logs for blockers. The default profile is `project`. The **Inspect** menu can request strict checks for review, manual checks and checked export. See the [CLI and MCP guide](AGENTS-LOCAL.md#example-plan-and-simulation) for examples.

For newer automatic D01 proposals, see [WB-04 and WB-05](REPAIRS.md). A manually supplied segment remains a descriptive comparison.

## Baseline and results

The checkout and local `origin/main` both pointed to `aebf8db24ec4e59d9193b3d68be78b884b2e5d3d`. Local diagnostic, simulation, CLI, MCP and desktop changes were preserved. An archive of that commit passed 10 active Rust tests. The pre-edit working tree passed 13. The updated tree passed 15. Each run skipped the same subprocess helper invoked by the cancellation test.

On the starting Linux build, both shipped plans failed with `stale_revision`. A label edit and a known trace repair each produced `comparable=false`, even though the latter removed an unconnected-items finding. All fault injections and engine tests used disposable project copies.

| Case | Expected and observed on the updated build |
|---|---|
| Twin RC templates | Both ran on an unchanged copy. The operating-point simulation passed with R1, C1, R2 and C2 bound. The schematic parser read 2k2 as 2,200 Ω and 4n7 as 4.7 nF. Edited templates, a changed deck and stale inputs were rejected. |
| Silkscreen label | Both reports passed. The comparison was current, with no finding changes. Reordering the checks preserved comparability. |
| Missing 3.81 mm F.Cu segment on /OUT1 | The supplied segment removed exactly one `unconnected_items` finding without introducing another. The source copy retained its gap. Strict mode withheld clearance for ignored checks. |
| Missing R2 pad 2 | Strict KiCad checks retained `lib_footprint_mismatch`, `track_dangling` and `net_conflict`. MCP explained the candidate evidence and refused to open the candidate as a project outside the root. |
| Evidence rejection | Unrelated copies, incomplete checks, mismatched profiles, changed parent or child files, altered manifest, changes, report or raw DRC data all prevented comparison. The response listed the reasons. |
| Batch reuse | A reordered check set reused the authenticated run. Changing the saved report forced a fresh run. Metadata named `profile` did not change batch policy. |
| Native desktop | The X11 run opened Twin RC, rendered both plots, found four nets, ten tracks and two vias, exercised undo/redo, checked the board and reviewed a staged label. The first Wayland run stalled during preview and was stopped. |

## Reproduction

Use the pinned Rust 1.100.0 toolchain. The installed KiCad CLI 10.0.8 reported support for ERC, DRC, parity, strict flags, zone preparation and the existing exports. Simulation used ngspice 47. Run the integration commands in a disposable checkout because the smoke script writes example specifications.

```bash
cargo fmt --all --check
cargo test --workspace --locked --offline
cargo clippy --workspace --locked --offline --all-targets -- -D warnings
cargo build --workspace --release --locked --offline
python3 scripts/candidate_test.py
python3 scripts/diagnostics_test.py
python3 scripts/agent_edges.py
python3 scripts/smoke.py
python3 scripts/regress.py
env -u WAYLAND_DISPLAY PCB_GUI_REVIEW_TWIN=1 python3 scripts/desktop_check.py --only 01
```

All listed checks passed on Linux. A Linux and Windows workflow now runs formatting, locked tests and Clippy. Hosted CI and Windows packaging have not been run here.

## Identity and limits

All 106 files initially present under `samples/` and `fixtures/`, including local KiCad preferences, matched their starting SHA-256 hashes. The table records SHA-256 unless marked otherwise.

| Input | Digest |
|---|---|
| Cargo.lock | `34c0deebeec5bb8530debfaea0d6a55f7dce3bc060d3cce64e0c9191d24903f6` |
| Starting local diagnostics.rs | `ef8fe75415d3a2fe7e607732b662f315b6aaa3e2de1677ea0524575ccf0e3fc0` |
| Starting local model_binding.rs | `2a6eb9ef7afd62cac9fb91178b34386c577ee13d26dad626295db25f04a4680c` |
| Twin RC PCB | `0102e569c3efc5969bc72da7ce2340167468e00c83b8373c4926a274a30bee72` |
| Twin RC Linux revision, BLAKE3 | `d32f89d45ab9726226355bac9ccd8645b599e6dfd53614b47b49db7cb508b09e` |
| KiCad CLI executable | `1baa8983757e58a717924f5ffcbbff3a72b0df4ee611f6d80c20306f6d40c0f9` |
| ngspice executable | `8542d92fb47fcd2e30eb6b22a44362bf8b2781fee6a9710f634cfde381c425a6` |

The host trusts its local run records. Moving a report or losing the record prevents trusted comparison. A process with write access to both storage locations can replace the evidence. Comparison covers a direct parent and its issued candidate report. It checks tracked dependencies, engine identity, selected flags, check sets, exclusions and ignored rules. External engine settings and shared libraries can still vary.

The trace was supplied from known fixture coordinates. Automatic route discovery, connectivity-intent verification, chat planning and physical testing remain future work. A resolved issue is a report difference. This release never certifies a fix automatically.
