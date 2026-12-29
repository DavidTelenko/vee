#!/usr/bin/env bash
# Head-to-head benchmark comparing `vee` against local Helix (`hx`) on startup + large-file open + render + quit.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VEE_BIN="$REPO_ROOT/target/release/vee"
HX_BIN="$(command -v hx || true)"

if [[ ! -x "$VEE_BIN" ]]; then
    echo "Building release binary..."
    cargo build --release --manifest-path "$REPO_ROOT/Cargo.toml"
fi

if [[ -z "$HX_BIN" ]]; then
    echo "Warning: hx (Helix) not found in PATH; measuring vee only."
else
    echo "Baseline Helix: $($HX_BIN --version)"
fi

python3 - "$VEE_BIN" "$HX_BIN" << 'PYEOF'
import os, pty, select, statistics, subprocess, sys, tempfile, time

vee_bin, hx_bin = sys.argv[1], sys.argv[2]

def make_rust_file(path, lines):
    with open(path, "w") as f:
        for i in range(lines):
            f.write(f"pub fn compute_{i}(x: usize, y: usize) -> usize {{ let z = x + y + {i}; z * 2 }}\n")

def make_oneliner_json(path, items):
    with open(path, "w") as f:
        f.write("[")
        for i in range(items):
            if i > 0:
                f.write(",")
            f.write(f'{{"id":{i},"name":"item_{i}","ok":true}}')
        f.write("]")

def measure_editor(cmd, runs=5):
    times_ms = []
    for _ in range(runs):
        master, slave = pty.openpty()
        t0 = time.perf_counter()
        proc = subprocess.Popen(cmd, stdin=slave, stdout=slave, stderr=slave, close_fds=True)
        os.close(slave)

        # Wait until the editor emits its first rendered frame (> 256 bytes of ANSI output)
        total_bytes = 0
        deadline = t0 + 10.0
        while time.perf_counter() < deadline:
            r, _, _ = select.select([master], [], [], 0.05)
            if r:
                data = os.read(master, 65536)
                if data:
                    total_bytes += len(data)
                    if total_bytes >= 256:
                        break
        t_first = (time.perf_counter() - t0) * 1000.0
        proc.terminate()
        try:
            proc.wait(timeout=0.5)
        except Exception:
            proc.kill()
            proc.wait()
        os.close(master)
        if total_bytes >= 256:
            times_ms.append(t_first)
    return statistics.median(times_ms), min(times_ms), max(times_ms)

with tempfile.TemporaryDirectory() as tmp:
    for line_count in [1000, 10000, 50000]:
        f = os.path.join(tmp, f"bench_{line_count}.rs")
        make_rust_file(f, line_count)
        vee_med, vee_min, vee_max = measure_editor([vee_bin, f])
        if hx_bin:
            hx_med, hx_min, hx_max = measure_editor([hx_bin, f])
            ratio = vee_med / hx_med if hx_med > 0 else 0
            print(
                f"{line_count:>6} lines | vee: {vee_med:6.1f} ms (min {vee_min:5.1f}) "
                f"| hx: {hx_med:6.1f} ms (min {hx_min:5.1f}) | ratio: {ratio:.2f}x",
                flush=True,
            )
        else:
            print(f"{line_count:>6} lines | vee: {vee_med:6.1f} ms (min {vee_min:5.1f})", flush=True)

    oneliner = os.path.join(tmp, "minified_1mb.json")
    make_oneliner_json(oneliner, 25000)
    vee_med, vee_min, vee_max = measure_editor([vee_bin, oneliner])
    if hx_bin:
        hx_med, hx_min, hx_max = measure_editor([hx_bin, oneliner])
        ratio = vee_med / hx_med if hx_med > 0 else 0
        print(
            f"1MB 1-liner  | vee: {vee_med:6.1f} ms (min {vee_min:5.1f}) "
            f"| hx: {hx_med:6.1f} ms (min {hx_min:5.1f}) | ratio: {ratio:.2f}x",
            flush=True,
        )
    else:
        print(f"1MB 1-liner  | vee: {vee_med:6.1f} ms (min {vee_min:5.1f})", flush=True)
PYEOF
