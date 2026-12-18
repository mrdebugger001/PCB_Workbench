"""Offline one-token action selection for the pinned Fedora PEFT export.

Each request is a bounded multiple-choice decision. Only the chosen index and
runtime measurements are returned. Native project access stays in Rust.
"""
import contextlib
import gc
import hashlib
import json
import os
from pathlib import Path
import sys
import time

ROOT = Path(sys.argv[1])
BASE = ROOT / "data/deepseek14b"
EXPORT = ROOT / "runs/PCB_DEEPSEEK14B_FEDORA_V1/export"
REVISION = "c73c785bf86971fa5bfd0912ca383a714e925210"
ADAPTER = "6ea3d4f6770f12485fad79dbd8461aeebe5bd1c30827283cabbf5a78b8250b76"
LETTERS = "ABCDEFGH"


def emit(**message):
    print(json.dumps(message), file=sys.__stdout__, flush=True)


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def load():
    global torch, attach, forward_qwen2_stage, prompt_ids, load_staged_qwen2_4bit
    os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1",
                      HF_HUB_DISABLE_TELEMETRY="1", TOKENIZERS_PARALLELISM="false")
    sys.path.insert(0, str(ROOT))
    emit(status="Checking local model and adapter")
    import torch
    from src.colab.inputs import verify_model, forward_qwen2_stage, prompt_ids
    from src.colab.inference14b import attach
    from src.colab.model_setup import load_staged_qwen2_4bit
    torch.set_num_threads(2)
    check(torch.cuda.is_available(), "CUDA unavailable for the local 14B adapter")
    torch.cuda.set_per_process_memory_fraction(0.62)
    integrity = json.loads((EXPORT / "integrity.json").read_text())
    check(integrity["adapter_model.safetensors"] == ADAPTER, "Unexpected adapter identity")
    for name in ("adapter_model.safetensors", "adapter_config.json", "tokenizer.json",
                 "tokenizer_config.json", "chat_template.jinja", "model.json"):
        check(hashlib.sha256((EXPORT / name).read_bytes()).hexdigest() == integrity[name],
              f"Modified export file {name}")
    cfg = json.loads((EXPORT / "adapter_config.json").read_text())
    meta = json.loads((EXPORT / "model.json").read_text())
    check(cfg["revision"] == meta["revision"] == REVISION and
          cfg["base_model_name_or_path"] == meta["repo_id"] and
          cfg["layers_to_transform"] == list(range(40, 48)) and
          set(cfg["target_modules"]) == {"q_proj", "k_proj", "v_proj", "o_proj"},
          "Incompatible adapter configuration")
    tok, actual = verify_model(BASE, meta)
    check(actual == meta, "Base or tokenizer differs from training manifest")
    check(tok.chat_template == (EXPORT / "chat_template.jinja").read_text(), "Template mismatch")
    return tok, dict(base=REVISION, adapter=ADAPTER, tokenizer=integrity["tokenizer.json"],
                     template=integrity["chat_template.jinja"], quantization="NF4", layers="40..47")


def stamp():
    return [(p.stat().st_size, p.stat().st_mtime_ns)
            for d in (BASE, EXPORT) for p in sorted(d.iterdir())
            if p.suffix in (".safetensors", ".json", ".jinja")]


def decide(tok, request, prove):
    labels = request["choices"]
    check(2 <= len(labels) <= len(LETTERS), "Invalid choice count")
    choices = "\n".join(f"{LETTERS[i]}. {label}" for i, label in enumerate(labels))
    prompt = [{"role": "system", "content": "Choose the best PCB Workbench action for the user. Reply with one option letter only."},
              {"role": "user", "content": f'{request["prompt"]}\nAvailable actions:\n{choices}\nAnswer with one letter.'}]
    ids = prompt_ids(tok, prompt) + tok.encode("The correct action is option", add_special_tokens=False)
    check(len(ids) <= 1024, "Prompt too long. Shorten your question.")
    tokens = [tok.encode(" " + k, add_special_tokens=False) for k in LETTERS[:len(labels)]]
    check(all(len(x) == 1 for x in tokens), "Unexpected action tokenization")
    inputs = [ids]
    if prove:
        inputs.extend(tok.encode(txt) for txt in ("Find an open trace", "Check this board"))
    free = torch.cuda.mem_get_info()[0] // 2**20
    check(free >= 4608, f"Need 4608 MiB free on GPU, found {free} MiB")
    with torch.no_grad():
        xs = [torch.tensor([x], device="cuda") for x in inputs]
        for start, end in [(0, 16), (16, 40), (40, 48)]:
            emit(status=f"DeepSeek · layers {start + 1}–{end} of 48")
            base = load_staged_qwen2_4bit(BASE, start, end, torch.bfloat16)
            if end < 48:
                xs = [forward_qwen2_stage(base.model, x, start, end) for x in xs]
                del base
                gc.collect()
                torch.cuda.empty_cache()
        model = attach(base, EXPORT)
        check(len([n for n, _ in model.named_parameters() if "lora_" in n]) == 64,
              "Incomplete adapter targets")

        def logits(x):
            y = forward_qwen2_stage(base.model, x, 40, 48)
            result = base.lm_head(base.model.norm(y[:, -1])).float()[0]
            check(torch.isfinite(result).all().item(), "Invalid logits")
            return result

        scores = logits(xs[0])[[x[0] for x in tokens]]
        proof = []
        for x in xs[1:]:
            first = logits(x)
            with model.disable_adapter():
                disabled = logits(x)
            restored = logits(x)
            delta = (first - disabled).abs().max().item()
            noise = (first - restored).abs().max().item()
            check(delta > noise, "Adapter activation inconclusive")
            proof.append(dict(delta=delta, repeat=noise))
        return dict(choice=scores.argmax().item(), input_tokens=len(ids), proof=proof,
                    peak_mib=torch.cuda.max_memory_allocated() // 2**20)


def main():
    tok = None
    for line in sys.stdin:
        try:
            started = time.monotonic()
            req = json.loads(line)
            if tok is None:
                files = stamp()
                tok, identity = load()
                proof = []
            check(files == stamp(), "Model files changed. Reconnect to verify.")
            reply = decide(tok, req, not proof)
            proof = reply.pop("proof") or proof
            gc.collect()
            torch.cuda.empty_cache()
            check(files == stamp(), "Model changed during inference")
            emit(**reply, identity=identity, proof=proof, seconds=round(time.monotonic()-started, 3))
        except Exception as exc:
            emit(error=str(exc)[:500])
            break


if __name__ == "__main__":
    with contextlib.redirect_stdout(sys.stderr):
        main()
