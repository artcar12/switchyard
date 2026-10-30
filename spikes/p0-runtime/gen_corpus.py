#!/usr/bin/env python3
"""The claude_index_speed corpus (crates/core/tests/claude_index_speed.rs), in the same shape (the size differs a
little from the Rust test's with the temp path's length, which appears 5 times a round): 400
transcripts x 30 rounds of user prompt, Read tool call, and a tool result whose ~12 KB
body appears twice (tool_result content and toolUseResult.file.content). Synthetic.

  python3 -I gen_corpus.py DIR      (writes DIR/.claude/projects/-corpus/s-NNNN.jsonl)
"""
import json, os, sys

FILES, ROUNDS = 400, 30


def file_body(seed):
    return "".join(f'\tlet v{i} = "line {seed}-{i}\\n"; // café ✓ {"x" * (i % 7)}\n' for i in range(300))


def main():
    home = sys.argv[1]
    root = os.path.join(home, "Projects")
    d = os.path.join(home, ".claude", "projects", "-corpus")
    os.makedirs(os.path.join(root, "garden"), exist_ok=True)
    os.makedirs(d, exist_ok=True)
    total = 0
    for f in range(FILES):
        out = []
        for r in range(ROUNDS):
            ts = f"2026-10-01T12:{r % 60:02}:{f % 60:02}.000Z"
            path = f"{root}/garden/src/f{r}.rs"
            body = file_body(f * ROUNDS + r)
            cwd = f"{root}/garden"
            lines = [
                {"type": "user", "uuid": f"u{f}-{r}", "timestamp": ts, "cwd": cwd, "gitBranch": "main", "isSidechain": False,
                 "message": {"role": "user", "content": f"please look at f{r}"}},
                {"type": "assistant", "uuid": f"a{f}-{r}", "timestamp": ts, "cwd": cwd, "isSidechain": False,
                 "message": {"role": "assistant", "model": "m", "content": [
                     {"type": "text", "text": "Reading it."},
                     {"type": "tool_use", "id": f"toolu_{f}_{r}", "name": "Read", "input": {"file_path": path}}]},
                 "usage": {"input_tokens": 1000, "output_tokens": 50}},
                {"type": "user", "uuid": f"t{f}-{r}", "timestamp": ts, "cwd": cwd, "isSidechain": False,
                 "message": {"role": "user", "content": [
                     {"type": "tool_result", "tool_use_id": f"toolu_{f}_{r}", "content": body}]},
                 "toolUseResult": {"type": "text", "file": {"filePath": path, "content": body, "numLines": 300}}},
            ]
            out.extend(json.dumps(l, ensure_ascii=False, separators=(",", ":")) + "\n" for l in lines)
        data = "".join(out).encode()
        total += len(data)
        with open(os.path.join(d, f"s-{f:04}.jsonl"), "wb") as fh:
            fh.write(data)
    print(f"{total / 1e6:.1f} MB in {FILES} transcripts")


if __name__ == "__main__":
    main()
