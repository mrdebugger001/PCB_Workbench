# Desktop Agent and shared jobs

The native Agent panel opens beside the saved schematic or board. Use **Agent** to toggle it, **Ctrl+J** to focus the prompt and **Layers** or **Inspector** to return to the usual right panel. Enter sends, Shift+Enter inserts a line, and **Stop** or **Ctrl+.** interrupts the current turn. The model loads on demand. Manual checks, viewing and editing remain available without a model.

## Try it on Twin RC

Open **File → Sample projects → Twin RC**. Select a provider and choose **Test model** to check its response. **Guided · no AI** works without a model. KiCad 10.x is required for checks and logical nets.

| Mode | Try saying | What to inspect |
|---|---|---|
| Ask | Trace /RET1 | Check the highlighted net and click a pad to inspect its native ID. Trace /OUT1 to change the target. |
| Diagnose | Check this board | Expand the action and tool cards for the provider decision, elapsed time, job ID, profile, checks and report path. Open **Problems** for the findings. |
| Diagnose | Why is /OUT1 disconnected? Show me both ends and check the schematic too. | The host compares assigned copper, KiCad findings, logical terminals and board pads. The shipped board is intact. The test below creates separate broken copies. |
| Diagnose | Explain this selected finding | Start from **Explain** beside a finding in Problems. The host reopens the saved report using the finding key. |
| Build | Stage the label REV A in an allowed silkscreen area and check the copy. | Automatic placement uses the pinned Twin RC example only. Review the source and candidate comparison, the staged preview and the separate candidate. |
| Build | Repair /OUT1 on a copy and check it | On an eligible open, inspect the [source and candidate overlay](REPAIRS.md). A missing pad blocks routing. |
| Build | Check staged changes on a copy | Place additions in Layout first. Use the existing Undo and Open candidate controls to manage the result. |

The host offers a short list of actions based on the mode, prompt, selected object and named or highlighted net. A model selects an action. Rust binds arguments to the active revision and writes the response from tool evidence. The UI streams progress and shows the completed answer. It does not generate arbitrary prose, execute model-supplied commands or automatically repair the original design. Use the manual actions for simulation, export and general editing.

A net's length sums assigned straight segments. A confirmed gap requires an active KiCad unconnected-items finding with both native IDs mapped to the same board net. Missing pads and ambiguous mappings are reported separately. The first report page bounds automatic diagnosis and up to 24 assigned pad links are shown alongside confirmed gap endpoints. Review the full report before drawing conclusions. The **Strict** setting is shared with the desktop Inspect menu. Ignored rules and exclusions prevent strict clearance.

## Local providers

* **DeepSeek 14B · Fedora** is the default for this workspace. It uses the trusted sibling PCB_LLM_TRAINING_ENGINE checkout, its Python virtual environment, local NF4 base under data/deepseek14b and the PCB_DEEPSEEK14B_FEDORA_V1 PEFT export under runs. Set PCB_TRAINING_ROOT to override the trusted checkout. A supervised subprocess communicates through pipes, uses offline loading and requires CUDA with at least 4608 MiB free. It verifies the export and base, checks adapter activation against two deterministic probes, and evaluates the available option tokens in three layer groups. Expand the decision for identity, activation deltas, latency and peak allocation.
* **Ollama · local** needs curl and a running server on 127.0.0.1 port 11434. Set PCB_OLLAMA_MODEL to an installed local GGUF tag. The default deepseek-r1:14b is a separate, unverified baseline. The host checks local model details before submitting a prompt. No model download or cloud fallback is requested.
* **Guided · no AI** uses explicit local command matching and the same Rust tools. Select this manually if a provider fails. **Retry** sends the question again with the current selection, mode and provider.

Only the prompt and action choices go to the provider. Keep sensitive information out of the prompt. The latest 16 completed turns per project and revision are stored locally under the Workbench cache in chat-v1. Reopened history is marked historical. **New chat** clears this revision's transcript. Reports, candidate copies and job records remain in their own output folders. The desktop defaults to a sibling folder named PCB Workbench Reports beside the cache. PCB_WORKBENCH_CACHE overrides the cache location.

## Scheduler behavior

The desktop, CLI and MCP server share workbench-runtime for queued checks, diagnosis, candidate review, simulation and exports. Chat also schedules inspection, finding explanations, traces and logical net reads. The existing preview and interactive netlist paths share the engine limit. Direct CLI and MCP index queries stay synchronous and batch retains its manifest and resume pipeline.

Each process owns its resource limits. The desktop uses one engine slot, two read slots and at most 16 outstanding tickets. Matching in-flight checks within the same scheduler share a worker when project, revision, checks, profile, engine, output, cache setting and timeout agree. Each subscriber can cancel independently. The final subscriber stops the worker. There is no machine-wide queue.

Each submission reserves a unique job-ID directory under the output root. The directory stores the revision and command fingerprint in input.json, atomic updates in status.json and an ownership lock. Poll get-job or MCP get_job using the same output root. A new process can read saved evidence and detect interrupted owners. Interrupted runs are marked failed on lookup. No edit is automatically replayed, and reusing a reserved ID fails. Use a new ID for a deliberate rerun after checking the saved files. See [local client commands](AGENTS-LOCAL.md).

## Reproduce the checks

Run from a source checkout with a desktop session and KiCad installed. The desktop harness drives the app's composer and navigation handlers on disposable copies. It saves JSON receipts and screenshots under target/validation/wb-02-03. Temporary projects and raw reports are removed at the end of each case.

```sh
cargo build --release --workspace --locked
cargo test --workspace --locked
python3 scripts/scheduler_test.py
python3 scripts/chat_test.py
python3 scripts/chat_test.py --provider fedora --case gap --case missing --case build --case probe
python3 scripts/chat_test.py --provider ollama --case probe
```

The default suite uses Guided mode and an explicit missing-provider test. On Linux with a working X11 display, prefix the desktop commands with `env -u WAYLAND_DISPLAY` if the compositor suspends background windows. The Ollama case requires a local service and an already installed model. The Fedora case requires the local training checkout and GPU.
