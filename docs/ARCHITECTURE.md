# Architecture and compatibility

## One index and evidence pipeline

`workbench-core` opens saved native KiCad files, resolves repeated sheets, indexes board geometry and dependencies, coordinates external engine work and writes versioned evidence. `workbench-cli` supplies Clap commands, batch scheduling and an rmcp standard I/O server. `workbench-ui` is the eframe desktop with a separate rendering worker. The CLI dependency graph excludes eframe and SVG rendering.

The [shared job scheduler](AGENT.md#scheduler-behavior) in `workbench-runtime` owns typed jobs, bounded admission, read and engine permits, matching check subscriptions, progress and durable status. The desktop calls `workbench-agent` directly for constrained local model decisions. Agent and manual commands use the same KiCad evidence pipeline. Neither the core nor the CLI depends on the model worker.

The index uses bounded S-expression parsing and signed integer nanometres. Decimal conversion handles scientific notation and sub-nm rounding with an explicit precision notice. Original bytes go to KiCad. Board drawing uses floating-point screen coordinates. Use the indexed item coordinates and `measure` for quantitative work. Sheet paths distinguish repeated symbols. Footprint graphics and pads use local transforms. In the tested board format, footprint rule-area contours already use board coordinates. Both legacy net codes and inline net names are recognized.

The saved-file revision includes content hashes of indexed design files, resolved dependencies and missing references. A new project path can have another project identity even if content matches. A simulation records the supplied model and deck separately. An engine run captures inputs in a temporary directory, checks hashes and retains a report in its own output folder. Input changes invalidate freshness. Checks represent saved state. The desktop watches the files it indexed and checks snapshots again before running work. Unsaved KiCad changes and arbitrary external dependencies cannot be inferred.

## Engines

Use `doctor` to inspect executable paths, versions and probed flags. Engine operations require stable KiCad 10.x and the corresponding CLI capabilities. Testing used 10.0.8 on Windows. SVG coordinate mapping is intentionally conservative and version-specific. A preview can be available without verified cross-probing. When individual hierarchical sheet export cannot identify the requested page reliably, the adapter uses a full sheet export and matches a unique expected instance name or reports that verification failed. The index does not try to reverse-engineer connectivity from SVG. Logical nets come from KiCad netlist export.

A completed command can yield `violated`. Warnings and errors both fail the configured check policy. Exclusions are retained separately. Parity requires explicit completion evidence. An unsupported mode, incomplete evidence, or missing required dependency cannot pass. The checked manufacturing flow refills and saves a snapshot, records the prepared board hash and requires passing checks before exporting the package. Engine logs, artifacts and hashes are retained in the job folder. Saved reports describe a particular revision and engine. External engine settings and global libraries can change independently of project files.

The default concurrency is one heavy job per server. Configure `--jobs` and `--queue` for MCP or `--jobs` for batch. Independent GUI, server and CLI processes have separate limits. The engine timeout defaults to 120 seconds per child. Cancellation uses a process group or job and stops the child. Reported engine memory is sampled, with a soft threshold configured by `PCB_ENGINE_MIB`, default 1536 MiB. This threshold records overages. It does not constrain OS memory allocation.

## Storage and resource limits

`PCB_WORKBENCH_CACHE` overrides the user cache directory. `PCB_CACHE_MIB` sets the disk cache trim target, default 128 MiB. Use `clear-cache` to clear recognized Workbench cache files. The desktop normally saves checks under the sibling `PCB Workbench Reports` folder. Exports and copy checks use a selected destination. The CLI defaults to `.workbench`. Reports remain until separately removed. Disk cache trimming is independent of process, GPU and engine memory. The GUI retains the active drawing, renders viewport textures with a 2800-pixel maximum dimension, updates them asynchronously and discards obsolete results. The interactive layout draws visible indexed geometry and labels, with a separate KiCad plot for detailed inspection.

## Scope of design changes

Only a revision-bound `Proposal` is accepted. Each operation is typed. The implementation checks layer and net membership, size constraints and coordinates, serializes known additions, preserves source content and parses the candidate before checking it. The copy contains the indexed project files. Unrelated files in the original folder are not copied. Reports include the parent revision and the candidate has its own content revision. The server does not accept scripts, in-place replacement requests or arbitrary S-expression fragments. The original project remains the rollback point. Save the JSON plan before closing if it is needed later.

Interactive editing of existing objects is deferred. A live editor integration would require detecting a supported editor version, verifying IPC capabilities per object type, binding edits to the expected revision and native IDs, and preserving a reversible change list. It would also need external-change handling, backups and rerunning the affected checks. This build does not launch a GUI for any headless request. **Open in KiCad** is an explicit desktop action.
