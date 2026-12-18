# WB-04 and WB-05 · Find a terminal and check one repair

Use a saved KiCad project with its schematic, board and local libraries. The bundled Twin RC is intact. The tests below create temporary fault examples and check that their inputs stay unchanged.

## Inspect the source

1. Open **Layout** and run **Checks** with F8. In **Problems**, use the links on the grouped finding. The original KiCad findings remain available below it. In **Agent → Diagnose**, try “Why is /OUT1 disconnected? Show me both ends and check the schematic too.”
2. Follow **R2.2** to the board pad and use the inspector to visit its schematic pin. Matching checks the reference, pin number, sheet instance, symbol UUID and footprint identity. Duplicate native IDs and ambiguous mappings cannot authorize a repair.
3. For **P02**, inspect **Pin R2.2** and **Expected R2.2**. The orange cross marks a projected library location. Workbench draws it only when a front-side footprint has a unique matching pad in the indexed project library. A pad with a different number at the same location gets its own link. Confirm the package and numbering in KiCad, synchronize the board and rerun checks. Workbench leaves the footprint untouched.

An open with intact terminals is **D01**. A missing terminal can also produce a dangling track. Workbench links related findings and refuses to route to an absent pad. Assigned net membership alone never establishes physical connectivity.

## Review a D01 candidate

With no staged changes, choose **Repair on copy** on an eligible finding or use **Agent → Build** and say “Repair /OUT1 on a copy and check it”. A new job checks the current source, tries one segment in a separate project and runs ERC, DRC and parity again under the same profile. Use **Source** and **Changes** in Layout to compare. Green marks a verified segment and amber marks an unverified proposal. **Open candidate** opens the separate project. The repair does not overwrite the source, stage an edit or export manufacturing files.

On the Twin RC test copy, the missing segment runs from R2.2 to TP2.1 on /OUT1. It is 3.81 mm long and 0.28 mm wide on F.Cu. The project profile resolves one unconnected-items finding with zero new findings. Two endpoint islands become one. Twin RC has ignored checks, so **Strict** withholds clearance even when the open disappears.

### Scope of verification

- The planner requires one active open, unique endpoint identities, matching schematic and board terminals, passed ERC and parity, and two endpoint islands. It uses the neighboring track for layer and width. The target net must use circular plated through pads and axis-aligned segments on one layer. The board must have two copper layers and one rectangular outline.
- The planner rejects ambiguous contacts, obstacles in the segment corridor and unsupported geometry such as locked items, zones, keepouts and custom rule files. The endpoint graph and conservative bounding boxes cover this limited case. KiCad checks the actual candidate under the selected rules.
- A verified repair requires current, authenticated reports, matching coverage and policy, an unchanged source, the exact planned board change, unchanged terminal mapping, one remaining island and no remaining candidate findings. Manual proposals always retain `verified_fix=false`. Review ignored checks and design requirements separately.

## CLI and MCP

For a saved project with a known gap, run the following from a source build. The output root should be separate from the project.

```bash
./target/release/pcbworkbench repair-open "$PROJECT" --net /OUT1 --profile project --out "$REPORTS" --json
```

MCP clients call `open_project`, submit `repair_open` with `path`, `revision`, `net` and optional `profile`, then poll `get_job`. Inspect execution, freshness and assessment. A refusal has no candidate. Check `data.comparison.verified_fix` and `data.comparison.repair` before reporting a repair. A candidate can exist even if verification was blocked. Use `data.source_evidence` and `data.baseline_report` to inspect the original finding. Reopen comparisons with both reports and the original host cache available.

Check reports include `problem_groups` (first 200), `group_count` and paged native issues. Group links contain display labels and project item IDs. Use `get_item` for details or query `expected_pads` for projected sites. Projected sites are excluded from copper and connectivity counts.

## Reproduce on Linux

Use KiCad 10 and a desktop session for the UI tests. Select `--provider fedora` in place of `guided` to exercise the [local model](AGENT.md#local-providers) on a configured machine.

```bash
cargo build --workspace --release --locked --offline
python3 scripts/repair_test.py
env -u WAYLAND_DISPLAY python3 scripts/chat_test.py --provider guided --case repair --case missing --out target/validation/wb-04-05
```

The CLI and MCP test also checks an intact board, a renumbered pad, locked geometry, strict coverage and changes to the source, plan or candidate. The desktop harness keeps screenshots and JSON receipts and removes the temporary projects.
