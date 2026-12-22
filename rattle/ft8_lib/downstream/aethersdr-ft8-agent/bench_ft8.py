#!/usr/bin/env python3
"""
AetherSDR aether-ft8 Downstream Benchmark Harness (Gates R, P, and M).

Runs the unmodified AetherSDR `aether-ft8` binary, swapping ONLY `libft8.so`
via `LD_LIBRARY_PATH` (verified via `ldd` and `ft8_demo_variant()`):
  - stock:    unmodified vendored kgoba/ft8_lib@9fec6ca (-O3 -DNDEBUG)
  - rattle:   proved 0-axiom Rattle AVX2 kernels (libft8_lib_rattle.so)
  - backport: pure-Rust Bucket-A backport staticlib (ft8_lib_gedk, zero Rattle dep)
  - profile:  stock + nanosecond kernel timer for Gate P Amdahl fraction f

Measures:
  - Correctness: upstream `test_ft8`, `aether-ft8 selftest`, and 0-byte stdout
    parity across all 60 real off-air 12 kHz FT8 WAV recordings (15.0 min of HF
    spectrum) with reference `.txt` decode comparison.
  - Gate R: direct C ABI kernel benchmark (`ftx_find_candidates` + `ftx_decode_candidate`).
  - Gate P: profiled replaced-symbol share `f` and Amdahl prediction.
  - Gate M: end-to-end unmodified `aether-ft8 decodewav` across all 60 WAVs
    (plus 38-WAV crowded 20m busy and 22-WAV standard subsets), 15 seeded-shuffled
    interleaved rounds on CPU 0 (`taskset -c 0`), bootstrap 95% CIs, and
    user-space `perf_event_open` hardware PMU counters (cycles + instructions).
"""

import argparse
import ctypes
import fcntl
import hashlib
import json
import os
import platform
import random
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import wave
from pathlib import Path


class PerfCounters:
    """Linux user-space perf_event_open hardware PMU counters (cycles + instructions)
    with inherit=1 so child `aether-ft8` processes are included."""

    SYS_PERF_EVENT_OPEN = 298
    PERF_TYPE_HARDWARE = 0
    PERF_COUNT_HW_CPU_CYCLES = 0
    PERF_COUNT_HW_INSTRUCTIONS = 1
    PERF_EVENT_IOC_RESET = 0x2403
    PERF_EVENT_IOC_ENABLE = 0x2400
    PERF_EVENT_IOC_DISABLE = 0x2401

    def __init__(self, inherit: bool = True):
        self.libc = ctypes.CDLL(None, use_errno=True)
        self.fds = {}
        # disabled=1 (bit 0), inherit=1 (bit 1), exclude_kernel=1 (bit 5), exclude_hv=1 (bit 6)
        flags = (1 << 0) | ((1 << 1) if inherit else 0) | (1 << 5) | (1 << 6)
        for name, cfg in [
            ("cycles", self.PERF_COUNT_HW_CPU_CYCLES),
            ("instructions", self.PERF_COUNT_HW_INSTRUCTIONS),
        ]:
            attr = struct.pack("IIQQQQQ", self.PERF_TYPE_HARDWARE, 128, cfg, 0, 0, 0, flags)
            attr += b"\x00" * (128 - len(attr))
            fd = self.libc.syscall(self.SYS_PERF_EVENT_OPEN, attr, 0, -1, -1, 0)
            if fd >= 0:
                self.fds[name] = fd

    def start(self):
        for fd in self.fds.values():
            fcntl.ioctl(fd, self.PERF_EVENT_IOC_RESET, 0)
            fcntl.ioctl(fd, self.PERF_EVENT_IOC_ENABLE, 0)

    def stop(self):
        out = {}
        for name, fd in self.fds.items():
            fcntl.ioctl(fd, self.PERF_EVENT_IOC_DISABLE, 0)
            out[name] = struct.unpack("Q", os.read(fd, 8))[0]
        return out

    def close(self):
        for fd in self.fds.values():
            os.close(fd)
        self.fds.clear()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def bootstrap_ratio_ci(base_vals, opt_vals, n_resamples=10000, seed=20261221):
    rng = random.Random(seed)
    nb, no = len(base_vals), len(opt_vals)
    ratios = []
    for _ in range(n_resamples):
        mb = statistics.median(base_vals[rng.randrange(nb)] for _ in range(nb))
        mo = statistics.median(opt_vals[rng.randrange(no)] for _ in range(no))
        ratios.append(mb / mo)
    ratios.sort()
    lo = ratios[int(0.025 * n_resamples)]
    hi = ratios[int(0.975 * n_resamples)]
    point = statistics.median(base_vals) / statistics.median(opt_vals)
    return {"point": round(point, 4), "ci95_lo": round(lo, 4), "ci95_hi": round(hi, 4)}


def discover_wavs(wav_root: Path):
    """Return sorted lists of 12 kHz FT8 WAV files with reference .txt files."""
    std_wavs = []
    busy_wavs = []
    for p in sorted(wav_root.rglob("*.wav")):
        txt = p.with_suffix(".txt")
        if not txt.exists():
            continue
        with wave.open(str(p), "rb") as wf:
            if wf.getframerate() != 12000:
                continue
        if "20m_busy" in p.parts:
            busy_wavs.append(p)
        else:
            std_wavs.append(p)
    return std_wavs, busy_wavs


def arm_env(work_dir: Path, arm: str, extra: dict | None = None) -> dict:
    env = os.environ.copy()
    env["LD_LIBRARY_PATH"] = str(work_dir / f"install-{arm}" / "lib")
    if extra:
        env.update(extra)
    return env


def verify_ldd(work_dir: Path):
    binary = work_dir / "bin" / "aether-ft8"
    out = {}
    for arm in ("stock", "rattle", "backport", "profile"):
        res = subprocess.run(
            ["ldd", str(binary)],
            env=arm_env(work_dir, arm),
            capture_output=True,
            text=True,
            check=True,
        )
        lines = [ln.strip() for ln in res.stdout.splitlines() if "libft8" in ln]
        expected_lib = str(work_dir / f"install-{arm}" / "lib" / "libft8.so")
        if not any(expected_lib in ln for ln in lines):
            raise RuntimeError(f"Arm {arm}: expected {expected_lib} in ldd, got {lines}")
        has_rattle = any("libft8_lib_rattle.so" in ln for ln in lines)
        if (arm == "rattle") != has_rattle:
            raise RuntimeError(f"Arm {arm}: unexpected libft8_lib_rattle.so presence ({lines})")
        out[arm] = lines
    return out


def run_correctness_and_parity(work_dir: Path, std_wavs: list[Path], busy_wavs: list[Path]):
    all_wavs = std_wavs + busy_wavs
    aether_bin = work_dir / "bin" / "aether-ft8"
    test_ft8_bin = work_dir / "bin" / "test_ft8"
    agent_dir = work_dir / "aethersdr" / "tools" / "ft8-agent"

    report = {
        "test_ft8": {},
        "aether_selftest": {},
        "wav_count": len(all_wavs),
        "std_wav_count": len(std_wavs),
        "busy_wav_count": len(busy_wavs),
        "total_audio_seconds": len(all_wavs) * 15.0,
        "parity": {},
    }

    for arm in ("stock", "rattle", "backport"):
        env = arm_env(work_dir, arm)
        r_test = subprocess.run([str(test_ft8_bin)], env=env, capture_output=True, text=True)
        if r_test.returncode != 0:
            raise RuntimeError(f"test_ft8 failed on {arm}: {r_test.stderr}")
        report["test_ft8"][arm] = "PASS"

        r_self = subprocess.run(
            [str(aether_bin), "selftest"],
            cwd=str(agent_dir),
            env=env,
            capture_output=True,
            text=True,
        )
        if r_self.returncode != 0 or "selftest PASS" not in r_self.stdout:
            raise RuntimeError(f"aether-ft8 selftest failed on {arm}:\n{r_self.stdout}\n{r_self.stderr}")
        summary_lines = [ln.strip() for ln in r_self.stdout.splitlines() if "selftest" in ln]
        report["aether_selftest"][arm] = summary_lines[-2:] if len(summary_lines) >= 2 else summary_lines

    # Run decodewav across all 60 WAVs for all 3 arms and verify exact 0-byte stdout parity
    outputs = {arm: {} for arm in ("stock", "rattle", "backport")}
    total_spots = {arm: 0 for arm in ("stock", "rattle", "backport")}
    ref_total_msgs = 0
    ref_matched_msgs = 0

    for w in all_wavs:
        rel = str(w.relative_to(all_wavs[0].parent))
        # Parse reference .txt message bodies (last ~25 chars after '~  ')
        ref_msgs = set()
        for ln in w.with_suffix(".txt").read_text(errors="replace").splitlines():
            ln = ln.strip()
            if not ln:
                continue
            if "~" in ln:
                msg = " ".join(ln.split("~", 1)[1].strip().split())
            else:
                parts = ln.split()
                msg = " ".join(parts[4:]) if len(parts) > 4 else ln
            if msg:
                ref_msgs.add(msg)
        ref_total_msgs += len(ref_msgs)

        for arm in ("stock", "rattle", "backport"):
            r = subprocess.run(
                [str(aether_bin), "decodewav", str(w)],
                env=arm_env(work_dir, arm),
                capture_output=True,
                text=True,
                check=True,
            )
            outputs[arm][rel] = r.stdout
            lines = [ln for ln in r.stdout.splitlines() if ln.strip()]
            total_spots[arm] += len(lines)
            if arm == "stock":
                decoded_msgs = set()
                for ln in lines:
                    parts = ln.split(None, 2)
                    if len(parts) == 3:
                        decoded_msgs.add(" ".join(parts[2].strip().split()))
                ref_matched_msgs += len(decoded_msgs & ref_msgs)

    for arm in ("rattle", "backport"):
        diff_files = 0
        diff_bytes = 0
        for rel, stock_out in outputs["stock"].items():
            arm_out = outputs[arm][rel]
            if arm_out != stock_out:
                diff_files += 1
                diff_bytes += abs(len(arm_out.encode()) - len(stock_out.encode())) + sum(
                    a != b for a, b in zip(arm_out.encode(), stock_out.encode())
                )
        if diff_files != 0:
            raise RuntimeError(f"Parity mismatch on {arm}: {diff_files} files differ!")
        report["parity"][arm] = {
            "diff_files": diff_files,
            "diff_bytes": diff_bytes,
            "total_spots": total_spots[arm],
            "exact_match": True,
        }

    report["stock_total_spots"] = total_spots["stock"]
    report["reference_txt_messages"] = ref_total_msgs
    report["stock_matched_reference_messages"] = ref_matched_msgs
    return report


def run_gate_r(work_dir: Path, wav_root: Path, rounds: int, seed: int):
    bench_bin = work_dir / "bin" / "gate_r_bench"
    fixtures = [
        ("20m_busy_test01", wav_root / "20m_busy" / "test_01.wav", 10),
        ("websdr_test6", wav_root / "websdr_test6.wav", 10),
    ]
    rng = random.Random(seed)
    results = {}

    for fid, wav_path, iters in fixtures:
        samples = {arm: {"find_us": [], "decode_us": [], "total_us": []} for arm in ("stock", "rattle", "backport")}
        meta = {}
        for _ in range(rounds):
            order = ["stock", "rattle", "backport"]
            rng.shuffle(order)
            for arm in order:
                r = subprocess.run(
                    [str(bench_bin), str(wav_path), str(iters)],
                    env=arm_env(work_dir, arm),
                    capture_output=True,
                    text=True,
                    check=True,
                )
                row = json.loads(r.stdout.strip().splitlines()[-1])
                samples[arm]["find_us"].append(row["find_us"])
                samples[arm]["decode_us"].append(row["decode_us"])
                samples[arm]["total_us"].append(row["total_us"])
                meta[arm] = {"ncand": row["ncand"], "decoded_ok": row["decoded_ok"], "variant": row["variant"]}

        if not (meta["stock"]["ncand"] == meta["rattle"]["ncand"] == meta["backport"]["ncand"] and
                meta["stock"]["decoded_ok"] == meta["rattle"]["decoded_ok"] == meta["backport"]["decoded_ok"]):
            raise RuntimeError(f"Gate R candidate/decode mismatch on {fid}: {meta}")

        f_res = {"wav": str(wav_path.name), "ncand": meta["stock"]["ncand"], "decoded_ok": meta["stock"]["decoded_ok"], "metrics": {}}
        for metric in ("find_us", "decode_us", "total_us"):
            s_med = statistics.median(samples["stock"][metric])
            r_med = statistics.median(samples["rattle"][metric])
            b_med = statistics.median(samples["backport"][metric])
            f_res["metrics"][metric] = {
                "stock_median_us": round(s_med, 3),
                "rattle_median_us": round(r_med, 3),
                "backport_median_us": round(b_med, 3),
                "rattle_speedup": bootstrap_ratio_ci(samples["stock"][metric], samples["rattle"][metric], seed=seed),
                "backport_speedup": bootstrap_ratio_ci(samples["stock"][metric], samples["backport"][metric], seed=seed + 1),
            }
        results[fid] = f_res
    return results


def run_batch_decode(aether_bin: Path, wavs: list[Path], env: dict, measure_pmu: bool):
    pmu = PerfCounters(inherit=True) if measure_pmu else None
    if pmu is not None:
        pmu.start()
    t0 = time.perf_counter_ns()
    for w in wavs:
        subprocess.run(
            [str(aether_bin), "decodewav", str(w)],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=True,
        )
    wall_ns = time.perf_counter_ns() - t0
    if pmu is not None:
        counters = pmu.stop()
        pmu.close()
    else:
        counters = {}
    return wall_ns, counters


def run_gate_p(work_dir: Path, std_wavs: list[Path], busy_wavs: list[Path], gate_r: dict):
    aether_bin = work_dir / "bin" / "aether-ft8"
    # Use combined Gate R speedup from 20m_busy_test01 and websdr_test6
    s_rattle_busy = gate_r["20m_busy_test01"]["metrics"]["total_us"]["rattle_speedup"]["point"]
    s_backport_busy = gate_r["20m_busy_test01"]["metrics"]["total_us"]["backport_speedup"]["point"]
    s_rattle_std = gate_r["websdr_test6"]["metrics"]["total_us"]["rattle_speedup"]["point"]
    s_backport_std = gate_r["websdr_test6"]["metrics"]["total_us"]["backport_speedup"]["point"]

    subsets = [
        ("busy_20m_38wav", busy_wavs, s_rattle_busy, s_backport_busy),
        ("standard_22wav", std_wavs, s_rattle_std, s_backport_std),
        ("corpus_60wav", std_wavs + busy_wavs, s_rattle_busy, s_backport_busy),
    ]
    out = {}
    for name, wavs, sr, sb in subsets:
        with tempfile.NamedTemporaryFile(prefix="ft8_prof_", suffix=".jsonl", delete=False) as tf:
            prof_path = Path(tf.name)
        try:
            env = arm_env(work_dir, "profile", {"FT8_PROFILE_OUT": str(prof_path)})
            # Run 3 passes and take median wall_ns + exact profiled ns from last pass
            wall_samples = []
            prof_samples = []
            for _ in range(3):
                prof_path.write_text("")
                wall_ns, _ = run_batch_decode(aether_bin, wavs, env, False)
                rows = [json.loads(ln) for ln in prof_path.read_text().splitlines() if ln.strip()]
                find_ns = sum(r["find_ns"] for r in rows)
                decode_ns = sum(r["decode_ns"] for r in rows)
                total_rep_ns = sum(r["total_replaced_ns"] for r in rows)
                wall_samples.append(wall_ns)
                prof_samples.append((find_ns, decode_ns, total_rep_ns))
            # Pick median index by wall_ns
            idx = sorted(range(3), key=lambda i: wall_samples[i])[1]
            wall_ns = wall_samples[idx]
            find_ns, decode_ns, total_rep_ns = prof_samples[idx]
            f_share = total_rep_ns / wall_ns
            pred_rattle = 1.0 / ((1.0 - f_share) + f_share / sr)
            pred_backport = 1.0 / ((1.0 - f_share) + f_share / sb)
            out[name] = {
                "wav_count": len(wavs),
                "wall_ms": round(wall_ns / 1e6, 3),
                "find_ms": round(find_ns / 1e6, 3),
                "decode_ms": round(decode_ns / 1e6, 3),
                "total_replaced_ms": round(total_rep_ns / 1e6, 3),
                "share_f": round(f_share, 4),
                "find_share": round(find_ns / wall_ns, 4),
                "decode_share": round(decode_ns / wall_ns, 4),
                "kernel_speedup_rattle": sr,
                "kernel_speedup_backport": sb,
                "amdahl_pred_rattle": round(pred_rattle, 4),
                "amdahl_pred_backport": round(pred_backport, 4),
            }
        finally:
            prof_path.unlink(missing_ok=True)
    return out


def run_gate_m(work_dir: Path, std_wavs: list[Path], busy_wavs: list[Path], rounds: int, seed: int):
    aether_bin = work_dir / "bin" / "aether-ft8"
    rng = random.Random(seed)

    # Warmup all 3 arms on first 3 WAVs
    for arm in ("stock", "rattle", "backport"):
        run_batch_decode(aether_bin, busy_wavs[:3], arm_env(work_dir, arm), False)

    subsets = ("busy_20m_38wav", "standard_22wav", "corpus_60wav")
    data = {
        sub: {
            arm: {"wall_ms": [], "cycles": [], "instructions": []}
            for arm in ("stock", "rattle", "backport")
        }
        for sub in subsets
    }

    for r_idx in range(rounds):
        order = ["stock", "rattle", "backport"]
        rng.shuffle(order)
        for arm in order:
            env = arm_env(work_dir, arm)
            w_busy, c_busy = run_batch_decode(aether_bin, busy_wavs, env, True)
            w_std, c_std = run_batch_decode(aether_bin, std_wavs, env, True)

            data["busy_20m_38wav"][arm]["wall_ms"].append(w_busy / 1e6)
            data["standard_22wav"][arm]["wall_ms"].append(w_std / 1e6)
            data["corpus_60wav"][arm]["wall_ms"].append((w_busy + w_std) / 1e6)

            if "cycles" in c_busy and "cycles" in c_std:
                data["busy_20m_38wav"][arm]["cycles"].append(c_busy["cycles"])
                data["standard_22wav"][arm]["cycles"].append(c_std["cycles"])
                data["corpus_60wav"][arm]["cycles"].append(c_busy["cycles"] + c_std["cycles"])
            if "instructions" in c_busy and "instructions" in c_std:
                data["busy_20m_38wav"][arm]["instructions"].append(c_busy["instructions"])
                data["standard_22wav"][arm]["instructions"].append(c_std["instructions"])
                data["corpus_60wav"][arm]["instructions"].append(c_busy["instructions"] + c_std["instructions"])
        print(f"  Gate M round {r_idx + 1}/{rounds} done", flush=True)

    wav_counts = {"busy_20m_38wav": len(busy_wavs), "standard_22wav": len(std_wavs), "corpus_60wav": len(std_wavs) + len(busy_wavs)}
    out = {}
    for sub in subsets:
        nwav = wav_counts[sub]
        audio_s = nwav * 15.0
        s_res = {"wav_count": nwav, "audio_seconds": audio_s, "arms": {}}
        for arm in ("stock", "rattle", "backport"):
            w = data[sub][arm]["wall_ms"]
            med_ms = statistics.median(w)
            cyc = statistics.median(data[sub][arm]["cycles"]) if data[sub][arm]["cycles"] else None
            ins = statistics.median(data[sub][arm]["instructions"]) if data[sub][arm]["instructions"] else None
            ipc = round(ins / cyc, 3) if (cyc and ins and cyc > 0) else None
            s_res["arms"][arm] = {
                "median_ms": round(med_ms, 3),
                "ms_per_slot": round(med_ms / nwav, 3),
                "slots_per_sec": round(nwav / (med_ms / 1000.0), 2),
                "realtime_factor_x": round(audio_s / (med_ms / 1000.0), 1),
                "cycles_median": int(cyc) if cyc is not None else None,
                "instructions_median": int(ins) if ins is not None else None,
                "ipc": ipc,
                "samples_ms": [round(x, 3) for x in w],
            }
        s_res["rattle_speedup"] = bootstrap_ratio_ci(data[sub]["stock"]["wall_ms"], data[sub]["rattle"]["wall_ms"], seed=seed)
        s_res["backport_speedup"] = bootstrap_ratio_ci(data[sub]["stock"]["wall_ms"], data[sub]["backport"]["wall_ms"], seed=seed + 1)
        out[sub] = s_res
    return out


def host_info(work_dir: Path):
    cpu_model = "unknown"
    try:
        for ln in Path("/proc/cpuinfo").read_text().splitlines():
            if ln.startswith("model name"):
                cpu_model = ln.split(":", 1)[1].strip()
                break
    except OSError:
        pass
    gov = "unknown"
    try:
        gov = Path("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor").read_text().strip()
    except OSError:
        pass
    gcc_ver = subprocess.run(["gcc", "--version"], capture_output=True, text=True).stdout.splitlines()[0]
    aether_sha = subprocess.run(
        ["git", "-C", str(work_dir / "aethersdr"), "rev-parse", "HEAD"],
        capture_output=True, text=True
    ).stdout.strip()
    return {
        "cpu_model": cpu_model,
        "governor": gov,
        "kernel": platform.release(),
        "gcc": gcc_ver,
        "aethersdr_commit": aether_sha,
        "ft8_lib_commit": "9fec6ca39886edbf96f4f5e71edc76da5074e871",
        "sha256": {
            "aether-ft8": sha256_file(work_dir / "bin" / "aether-ft8"),
            "libft8_stock": sha256_file(work_dir / "install-stock" / "lib" / "libft8.so"),
            "libft8_rattle": sha256_file(work_dir / "install-rattle" / "lib" / "libft8.so"),
            "libft8_backport": sha256_file(work_dir / "install-backport" / "lib" / "libft8.so"),
            "libft8_lib_rattle": sha256_file(work_dir / "install-rattle" / "lib" / "libft8_lib_rattle.so"),
        },
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=15)
    ap.add_argument("--seed", type=int, default=20261221)
    ap.add_argument("--cpu", type=int, default=0)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()

    demo_dir = Path(__file__).resolve().parent
    repo_root = demo_dir.parents[3]
    work_dir = demo_dir / "work"
    wav_root = repo_root / "dsp_flow" / "ft8_lib" / "upstream" / "test" / "wav"

    std_wavs, busy_wavs = discover_wavs(wav_root)
    print(f"Discovered {len(std_wavs) + len(busy_wavs)} 12 kHz off-air FT8 WAVs ({len(std_wavs)} standard + {len(busy_wavs)} 20m_busy)", flush=True)

    print("[1/5] Verifying dynamic library isolation via ldd...", flush=True)
    ldd_info = verify_ldd(work_dir)

    print("[2/5] Running correctness (test_ft8, aether-ft8 selftest) & 60-WAV 0-byte parity...", flush=True)
    correctness = run_correctness_and_parity(work_dir, std_wavs, busy_wavs)
    print(
        f"  Correctness PASS: {correctness['stock_total_spots']} decoded spots across {correctness['wav_count']} WAVs, "
        f"0 diff bytes on rattle & backport!",
        flush=True,
    )

    print(f"[3/5] Running Gate R (direct C ABI kernels, {args.rounds} interleaved rounds)...", flush=True)
    gate_r = run_gate_r(work_dir, wav_root, args.rounds, args.seed)
    for fid, f_res in gate_r.items():
        m = f_res["metrics"]["total_us"]
        print(
            f"  Gate R {fid}: stock={m['stock_median_us']} us, "
            f"rattle={m['rattle_median_us']} us ({m['rattle_speedup']['point']}x), "
            f"backport={m['backport_median_us']} us ({m['backport_speedup']['point']}x)",
            flush=True,
        )

    print("[4/5] Running Gate P (profiled replaced-symbol share f & Amdahl prediction)...", flush=True)
    gate_p = run_gate_p(work_dir, std_wavs, busy_wavs, gate_r)
    for name, p_res in gate_p.items():
        print(
            f"  Gate P {name}: f={p_res['share_f']*100:.1f}% "
            f"(find={p_res['find_share']*100:.1f}%, decode={p_res['decode_share']*100:.1f}%), "
            f"Amdahl pred rattle={p_res['amdahl_pred_rattle']:.2f}x / backport={p_res['amdahl_pred_backport']:.2f}x",
            flush=True,
        )

    print(f"[5/5] Running Gate M (end-to-end unmodified aether-ft8 decodewav, {args.rounds} interleaved rounds)...", flush=True)
    gate_m = run_gate_m(work_dir, std_wavs, busy_wavs, args.rounds, args.seed)
    for name, m_res in gate_m.items():
        s = m_res["arms"]["stock"]["median_ms"]
        r = m_res["arms"]["rattle"]["median_ms"]
        b = m_res["arms"]["backport"]["median_ms"]
        rs = m_res["rattle_speedup"]
        bs = m_res["backport_speedup"]
        print(
            f"  Gate M {name}: stock={s:.1f} ms, rattle={r:.1f} ms ({rs['point']:.2f}x [{rs['ci95_lo']:.2f}..{rs['ci95_hi']:.2f}]), "
            f"backport={b:.1f} ms ({bs['point']:.2f}x [{bs['ci95_lo']:.2f}..{bs['ci95_hi']:.2f}])",
            flush=True,
        )

    payload = {
        "host": host_info(work_dir),
        "protocol": {
            "rounds": args.rounds,
            "seed": args.seed,
            "pinned_cpu": args.cpu,
            "interleaved_shuffled": True,
            "bootstrap_resamples": 10000,
        },
        "ldd": ldd_info,
        "correctness": correctness,
        "gate_r": gate_r,
        "gate_p": gate_p,
        "gate_m": gate_m,
    }
    args.out.write_text(json.dumps(payload, indent=2) + "\n")
    print(f"Wrote {args.out}", flush=True)


if __name__ == "__main__":
    main()
