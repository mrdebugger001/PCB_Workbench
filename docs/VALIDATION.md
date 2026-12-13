# Validation report

Local Windows x64 run on 13 December 2026. The supported path used Rust 1.100.0 GNU, KiCad CLI 10.0.8, ngspice 47 and Python 3.12. The development system had a Ryzen 7 7840HS, eight physical cores and 15,655 MiB RAM. The included [machine-readable results](validation.json) contain sample revisions and summary evidence.

## Outcomes

| Project | Layers | Pads | Straight tracks | Vias | Desktop | Direct MCP | Local model |
|---|---:|---:|---:|---:|---|---|---|
| Twin RC | 2 | 11 | 10 | 2 | Passed | Passed | Passed |
| Beacon 8 | 4 | 56 | 40 | 8 | Passed | Passed | Passed |
| Octave DAC | 4 | 42 | 32 | 0 | Passed | Passed | Passed |
| CellSense 16 | 6 | 256 | 240 | 48 | Passed | Passed | Passed |
| Atlas 64 | 8 | 1,280 | 1,280 | 256 | Passed | Passed | Passed |

Every synthetic project passed the configured ERC, DRC and schematic/board parity checks. These are software fixtures. A check pass does not establish circuit function or fabrication readiness. There was no hardware testing or engineering sign-off.

- **Desktop** used the actual release application, not UI mocks. The opt-in validation path drove its production actions and read back a rendered frame. It loaded the root sheet and last sheet, verified KiCad plot mappings, opened Layout, exercised layer visibility and a net trace, measured a 3-4-5 triangle, staged a segment, undid and redid it, loaded a netlist and ran checks. Design-file hashes matched afterward. This does not exercise every physical mouse gesture or every menu item.
- **Additional private regression** opened the saved six-layer TriCore BMS and its Regulators sheet on page 15. The board had 670 pads, 321 vias, 1,015 straight segments and 190 nets. ERC, DRC and parity passed on the saved revision. Its files and screenshots are excluded from the portable release and from Ollama inputs.
- **Direct MCP** negotiated protocol 2025-11-25 and 13 tools. Tests paged all 1,001 schematic components, checked reference and item ID uniqueness per design, resolved item IDs, measured anchors, traced assigned nets, read logical nets, polled check jobs, read reports, and exported BOM, netlist, schematic SVG and board SVG on each project. Source hashes matched. On Twin RC the test accepted a separate label copy, found violations in a deliberately shorted route and rejected an invalid drill before checking. A separate fixture exercised queue cancellation, stale completed jobs, stale reports and rejected stale resubmission.
- **Ollama** used the installed DeepSeek-R1-0528-Qwen3-8B Q4_K_XL model through a loopback-only constrained host. The first long JSON chat generation timed out after 180 seconds. The smaller choice protocol completed 15 decisions over five projects, with one check set, one BOM and one selected net trace each. The host handled paths, jobs and revisions. The model had no unrestricted editing access.
- **Regression suite** exercised real violations, absent engines and dependencies, unannotated symbols, exclusions, rotated and mirrored repeated instances, hierarchical sheet selection, malformed and unsupported input, rule changes, stale snapshots, timeout and cancellation. The slow subprocess helper is ignored as a standalone test and invoked by its parent test. All ten active Rust tests passed. Formatting and release Clippy with warnings denied passed.
- **Exports and simulation** verified a zone-refilled board hash and matching checked manufacturing output, including a drill file and Gerbers. The ideal divider produced 2.5 V at its operating point, a DC sweep ended at 2 V, the AC case ended at magnitude 0.707107 V, and the RC transient ended at 3.160617 V. Twin RC gave 5 V at its ideal DC operating point. Imported executable directives were rejected.

## Fixed during testing

The original coordinate `190.49999999999997` is now indexed as 190,500,000 nm without rewriting source. The synthetic projects initially exposed silkscreen size and overlap warnings. Those defects were corrected in the generator. Visual inspection of a real board caught double translation of footprint keepouts and prompted a dedicated coordinate test. A Windows process-inspection race in the test harness was fixed and the affected suite passed on rerun.

## Performance observations

Measurements are single-machine observations under normal desktop activity. They are neither portable guarantees nor a benchmark against interactive KiCad editing. First frame is measured from application entry to a frame readback. P95 is taken over 120 texture-pan intervals or 51 post-warmup tool calls. CPU was sampled over five seconds, with 100% representing one core. Concurrent desktop tests may affect times. No forced cold OS-cache run or separate GPU allocation measurement was performed.

| Release observation | Measured |
|---|---:|
| Empty GUI first frame, first and second runs | 324 and 323 ms |
| Empty GUI idle RSS and CPU, first run | 104.3 MiB and 0.0% |
| Empty GUI idle RSS and CPU, second run | 107.9 MiB and 1.6% |
| Medium board SVG ready | 2,557 ms |
| Medium GUI idle RSS and CPU | 161.0 MiB and 0.0% |
| Medium cached SVG pan p95 | 8.02 ms |
| Small paired project cached SVG pan p95 | 7.10 ms |
| Idle headless MCP RSS | 8.99 MiB |
| First metadata call, subsequent p95 | 117.0 and 6.80 ms |
| Report page p95 | 0.86 ms |

The medium fixture contains 500 footprints and 5,000 tracks. The stress generator creates 2,000 footprints and 50,000 tracks for index testing. The SVG pan measurement does not measure the new multilayer renderer. In an earlier pipeline run of eight sequential uncached DRC jobs, host peak was 9.7 MiB, aggregate sampled peak was 1,599.8 MiB, elapsed time was 31.99 seconds and a matching resumed batch took 0.53 seconds. One direct KiCad DRC took 3.52 seconds and the corresponding Workbench run took 3.95 seconds. This small sample cannot establish a general speed advantage or memory bound. One engine sample exceeded the 1,536 MiB soft target. Independent GPU memory, extended stress interaction, Linux, macOS, other engine versions and complete editor parity remain unverified.

## Reproduce

From the source root with the tested external tools on PATH, run the following. The optional benchmark and process regression scripts also require psutil. The fixture generator rewrites only its generated fixture directories. Use a clean checkout when regenerating.

```powershell
.\scripts\build.ps1 -Gnu -Verify
python scripts/fixtures.py --bench
python scripts/samples.py --out target/regenerated-samples
python scripts/smoke.py
python scripts/regress.py
python scripts/agent_edges.py
python scripts/desktop_check.py
python examples/local_agent.py
python examples/local_agent.py --ollama
python scripts/bench.py ui host batch
```

Desktop validation requires an interactive desktop. The benchmark host test reads an existing report, so run the smoke suite first. Regenerating the sample set requires local KiCad netlist export. The sample and fixture libraries are synthetic, local and self-contained.
