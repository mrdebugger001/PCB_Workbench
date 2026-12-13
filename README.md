# PCB Workbench

A local Windows desktop and headless toolkit for saved KiCad designs. The GUI, CLI and MCP server use one shared Rust core. This build adds interactive multilayer inspection and typed additions on separate project copies.

## Quick start

Extract the entire portable archive. Run `pcbworkbench-gui.exe`. In a source checkout, use `target/release/pcbworkbench-gui.exe` after building.

1. **Open** a bundled example under **File → Sample projects**. Ctrl+O accepts a KiCad project, schematic or board. You can also drop a file or folder on the window. Choose a specific file if a folder has more than one project. Save any changes in KiCad first.
2. **Inspect** the schematic by sheet and the board in **Layout**. Drag to pan, scroll to zoom and press F to fit. Ctrl+F searches symbols or footprints. Click a result to inspect it and cross-probe between documents. In Layout, use Appearance to activate or hide layers, isolate copper, toggle object categories and filter selection. Double-click a pad or track to highlight its net. **KiCad plot** requests an SVG for the current layer and board outline.
3. **Check** saved files with F8 or **Run checks**. Inspect also offers individual ERC, DRC and parity checks. Expand Problems for findings and raw logs. Rule violations are different from engine failures. Changed inputs make results stale. Reload the saved project before acting on them.
4. **Export** SVG, BOM, netlist, Gerber or drill data to a chosen folder. Each run writes a new subfolder. Use **Checked manufacturing package** to require the implemented checks and use the prepared board. Individual exports do not imply a check pass. Review the evidence, exclusions, limitations and artifacts before relying on output.
5. **Connect a local agent** with **Tools → Copy MCP server configuration** after opening the intended project. Paste it into your local client's MCP configuration. See [the local agent guide](docs/AGENTS-LOCAL.md) for the standalone server, JSON and sample clients.

## Work on a copy

Press M and click two points to measure. Snap targets visible copper anchors and the selected grid. Set Zero to change the displayed coordinate origin. The status strip shows distances in mm or mil. Grid, track and via settings are in mm. Selecting a net reports the sum of straight track lengths by assignment. Use DRC to check connections.

Select a copper layer and net, press X, and click a start and successive endpoints for straight segments. V places a through via. Place also supports text, lines and rectangles on supported drawing layers. Escape or right-click ends the current tool. Ctrl+Z and Ctrl+Y undo and redo staged additions. Cyan additions remain in memory until exported. Use **Edit → Copy staged changes as JSON** to preserve a plan before closing.

**Check copy** or **File → Save and check candidate** creates a new directory with `changes.json`, a candidate project and a KiCad report. Results refer to that candidate revision. Review the report even when the tool executed successfully. **Open candidate** switches to that project after discarding the in-memory preview. Your source files stay unchanged. Ordinary checks and exports always use the currently open saved project, excluding staged changes.

This is an explicit copy workflow. Existing objects cannot be dragged, deleted, rerouted or edited in place. For footprint placement, full interactive routing, symbol editing, 3D and live design work, use **Open in KiCad**. KiCad is a separate application. The interactive Layout approximates graphics, lettering and pad shapes and shows zone boundaries. Inspect the KiCad plot or editor for actual plotted copper and detailed artwork.

## Included examples

| Project | Copper layers | Footprints | Sheets | Board nets | What it exercises |
|---|---:|---:|---:|---:|---|
| [Twin RC](samples/01_Twin_RC) | 2 | 7 | 1 | 4 | Long decimal coordinates, passive filter and ideal SPICE model |
| [Beacon 8](samples/02_Beacon_8) | 4 | 40 | 3 | 24 | Repeated indicator banks and shared sheet instances |
| [Octave DAC](samples/03_Octave_DAC) | 4 | 26 | 1 | 17 | Passive ladder, multilayer traces without vias |
| [CellSense 16](samples/04_CellSense_16) | 6 | 160 | 5 | 80 | BMS-style passive analog input emulator |
| [Atlas 64](samples/05_Atlas_64) | 8 | 768 | 17 | 384 | Large repeated-channel design and pagination |

These synthetic test designs are for software validation. CellSense has no battery control or protection functions. The original TriCore design is excluded from the distribution.

## Engines and build

The release was tested on Windows 11 x64 with external KiCad 10.0.8 and ngspice 47. KiCad CLI discovery checks the standard Windows KiCad 10.0 bin directory and PATH. Set `KICAD_CLI` to a full executable path to override it. Optional simulation uses `NGSPICE`, `C:\Spice64\bin` or PATH. Choose the console executable on Windows. Engines and models are external to the archive. The local workspace also provides `scripts/start.ps1` for the test installation.

Use the pinned Rust 1.100.0 toolchain and Cargo.lock. For MSVC, install Visual Studio C++ build tools and the Windows SDK. The tested GNU alternative uses the matching Rust GNU toolchain with MinGW-w64 binutils, including dlltool and as. Run in the source root.

```powershell
.\scripts\build.ps1 -Verify
# GNU alternative with matching stable GNU toolchain
.\scripts\build.ps1 -Gnu -Verify
# Create a fresh portable archive from built binaries
python scripts/package.py
```

A portable archive includes the two binaries, samples, fixtures, examples, documentation and notices. The source workspace includes build scripts and tests. See [architecture](docs/ARCHITECTURE.md), [validation](docs/VALIDATION.md) and [third-party notices](THIRD_PARTY_NOTICES.md).
