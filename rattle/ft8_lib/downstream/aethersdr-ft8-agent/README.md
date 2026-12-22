# Downstream Demo: `ft8_lib` → AetherSDR (`aether-ft8`)

**Headline:** Swapping only `libft8.so` under the unmodified [AetherSDR](https://github.com/aethersdr/AetherSDR) `tools/ft8-agent` (`aether-ft8`, commit `274c0092`, which vendors `kgoba/ft8_lib@9fec6ca`) accelerates end-to-end off-air FT8 decoding across **60 real HF WAV recordings (15.0 minutes of 20m/40m amateur radio spectrum)** by **`1.94×` overall** (**`2.03×`** on the 38 crowded 20m busy recordings, **`2.12×`** on the 22 standard recordings) using our formally proved 0-axiom Rattle AVX2 kernels (**`1.79×` / `1.81×` / `1.89×`** via the zero-Rattle pure-Rust backport) — cutting end-to-end retired instructions by **`2.34×`** (`15.07B → 6.45B`) and CPU cycles by **`2.07×`** (`4.90B → 2.37B`), with **exact `0`-byte stdout parity across all 931 decoded FT8 spots** and both `aether-ft8 selftest` and upstream `test_ft8` passing.

## 1. Injection & Isolation

AetherSDR's `tools/ft8-agent` (`aether-ft8`) vendors `kgoba/ft8_lib@9fec6ca` in-tree (with `encode.c` pruned) and exposes a standalone `decodewav <file.wav>` batch CLI and a `selftest` suite requiring no radio hardware or Qt. Zero lines of `agent.c` or `grayline.c` were modified. We compile `aether-ft8` once dynamically linked against `libft8.so` (`-O3 -DNDEBUG -std=gnu11`), and build four `libft8.so` variants with identical Release C flags (`-O3 -DNDEBUG -std=gnu11 -fPIC -DHAVE_STPCPY`), swapping only `LD_LIBRARY_PATH`:

| Arm | `libft8.so` Implementation | Replaced Symbols | Dispatch & Thread Safety |
|---|---|---|---|
| **Arm A (Stock)** | Unmodified AetherSDR vendored `kgoba/ft8_lib@9fec6ca` | None | Stock scalar C |
| **Arm B1 (Rattle Opt)** | `adapter_rattle.c` → proved `libft8_lib_rattle.so` (`0` axioms, `0` `ud2`) | `ftx_find_candidates`, `ftx_decode_candidate`, `bp_decode`, `ftx_compute_crc` | `__builtin_cpu_supports("avx2")` + stock fallback; `pthread_once` LUTs, `_Thread_local` scratch |
| **Arm B2 (Backport)** | `adapter_backport.c` → pure-Rust `ft8_lib_gedk` staticlib (zero Rattle dep) | `ftx_find_candidates`, `ftx_decode_candidate`, `bp_decode`, `ftx_compute_crc` | `is_x86_feature_detected!("avx2")` + stock fallback; `OnceLock` LUTs, `thread_local!` scratch |
| **Arm Profile (Gate P)** | `adapter_profile.c` → stock C + `CLOCK_MONOTONIC_RAW` timer | Wraps the same 4 symbols | Stock scalar C |

All untouched `libft8.so` components (`common/monitor.c`, `common/wave.c`, `fft/kiss_fft.c`, `fft/kiss_fftr.c`, `ft8/constants.c`, `ft8/message.c`, `ft8/text.c`) are compiled from identical unmodified vendored objects. Every run verifies `ldd` on `work/bin/aether-ft8` to confirm the exact `install-<arm>/lib/libft8.so` (and `libft8_lib_rattle.so` for Arm B1 only) is loaded.

## 2. Correctness & Parity

- **Upstream `ft8_lib` unit tests (`test_ft8`):** **`PASS`** on **Stock**, **Rattle Opt**, and **Backport**.
- **Dependent self-test (`aether-ft8 selftest`):** **`selftest PASS`** (`20 spot frequencies agree with the reference` on `websdr_test6.wav`, plus persistence, DAX fallback, RR73, grid, busy-cycle, budget, and radio-line checks) on **Stock**, **Rattle Opt**, and **Backport**.
- **60-WAV off-air corpus parity (Stock vs Rattle Opt vs Backport):** Across all 60 real 12 kHz off-air FT8 recordings in `dsp_flow/ft8_lib/upstream/test/wav/` (22 standard WebSDR / `191111_*` recordings + 38 crowded `20m_busy/test_*.wav` recordings = `900.0 s` / `15.0 min` of real HF spectrum):
  - **`931 / 931` decoded spots** on Stock, Rattle Opt, and Backport.
  - **`diff_files = 0`**, **`diff_bytes = 0`** across every callsign, grid square, SNR, frequency (Hz), and message body.
  - Against the 60 bundled WSJT-X reference `.txt` files (`1,289` total messages), stock `ft8_lib` (without OSD or signal subtraction, as documented in AetherSDR's `ft8_lib/PROVENANCE.md`) matches `843` reference messages; Rattle Opt and Backport match stock 100.0% byte-for-byte.

## 3. Benchmark Results (Gates R, P, and M)

**Host:** AMD Ryzen 9 7900X3D (governor: `performance`), Linux `7.3.6-11-omarchy`, `gcc (GCC) 16.2.1 20260810`.  
**Protocol:** Unmodified `aether-ft8` binary swapping `LD_LIBRARY_PATH` per arm, seeded-shuffled interleaved order (`seed=20261221`), pinned to a single uncontended X3D core (`PIN_CPU=4`, 15 rounds; default `./run` pins CPU 0). Bootstrap 95% CIs (`10,000` resamples). Hardware PMU counters (`cycles`, `instructions`) via Linux user-space `perf_event_open` with `inherit=1` (fresh fds per batch so inherited child counts start at zero).

### Gate R (Direct C ABI Kernel vs GCC 16.2 `-O3 -DNDEBUG`)

| Fixture & Kernel | Stock Median (µs) | Rattle Opt Median (95% CI) | Backport Median (95% CI) |
|---|---:|---:|---:|
| `20m_busy/test_01.wav` — `ftx_find_candidates` (140 cands) | 1931.87 | **127.08 µs · 15.20×** `[15.09..15.75]` | **308.50 µs · 6.26×** `[6.22..6.45]` |
| `20m_busy/test_01.wav` — `ftx_decode_candidate` (140 cands, 50 ok) | 7458.56 | **1575.84 µs · 4.73×** `[4.69..4.91]` | **2266.27 µs · 3.29×** `[3.27..3.41]` |
| `20m_busy/test_01.wav` — **Combined decode stage** | 9459.93 | **1700.95 µs · 5.56×** `[5.48..5.67]` | **2579.45 µs · 3.67×** `[3.62..3.75]` |
| `websdr_test6.wav` — `ftx_find_candidates` (140 cands) | 1940.43 | **122.63 µs · 15.82×** `[15.54..16.79]` | **314.17 µs · 6.18×** `[6.03..6.52]` |
| `websdr_test6.wav` — `ftx_decode_candidate` (140 cands, 57 ok) | 7057.90 | **1488.14 µs · 4.74×** `[4.58..4.91]` | **2147.26 µs · 3.29×** `[3.06..3.44]` |
| `websdr_test6.wav` — **Combined decode stage** | 9159.39 | **1620.54 µs · 5.65×** `[5.44..5.85]` | **2461.42 µs · 3.72×** `[3.32..3.88]` |

### Gate P (Profiled Kernel Share & Amdahl Prediction)

Measured via `install-profile/lib/libft8.so` across the unmodified `aether-ft8 decodewav` CLI (including WAV file I/O, Hann window + 3840-point KissFFT waterfall `monitor_process`, message unpacking, and per-file process startup):

| Workload | Replaced Share `f` | `ftx_find_candidates` | `ftx_decode_candidate` | Amdahl Pred (Rattle / Backport) |
|---|---:|---:|---:|---:|
| `busy_20m_38wav` (38 WAVs, 9.5 min) | 55.9% | 17.7% | 38.2% | `1.85×` / `1.69×` |
| `standard_22wav` (22 WAVs, 5.5 min) | 57.2% | 18.4% | 38.8% | `1.89×` / `1.72×` |
| `corpus_60wav` (all 60 WAVs, 15.0 min) | 54.4% | 17.5% | 37.0% | `1.81×` / `1.66×` |

### Gate M (End-to-End Unmodified `aether-ft8 decodewav`, 15 Interleaved Rounds)

| Workload | Stock Median (ms/slot · RT) | Rattle Opt Median (95% CI) | Backport Median (95% CI) | Instructions (Stock → Rattle) | Cycles (Stock → Rattle) |
|---|---:|---:|---:|---:|---:|
| `corpus_60wav` (60 WAVs, 15.0 min) | 1302.2 ms (21.70 ms · 691× RT) | **669.8 ms · 1.94×** `[1.79..2.15]` (11.16 ms · 1344× RT) | **727.7 ms · 1.79×** `[1.63..1.91]` (12.13 ms · 1237× RT) | 15.07B → **6.45B** (`2.34×` fewer) | 4.90B → **2.37B** (`2.07×` fewer) |
| `busy_20m_38wav` (38 WAVs, 9.5 min) | 811.7 ms (21.36 ms · 702× RT) | **400.5 ms · 2.03×** `[1.71..2.14]` (10.54 ms · 1423× RT) | **448.0 ms · 1.81×** `[1.63..1.92]` (11.79 ms · 1272× RT) | 9.54B → **4.09B** (`2.33×` fewer) | 3.10B → **1.50B** (`2.07×` fewer) |
| `standard_22wav` (22 WAVs, 5.5 min) | 494.6 ms (22.48 ms · 667× RT) | **233.8 ms · 2.12×** `[1.68..2.27]` (10.63 ms · 1412× RT) | **261.4 ms · 1.89×** `[1.43..2.01]` (11.88 ms · 1263× RT) | 5.54B → **2.36B** (`2.34×` fewer) | 1.79B → **0.87B** (`2.07×` fewer) |

**Prediction vs. measurement:** Measured Gate M wall-time speedups (`1.94×–2.12×` Rattle, `1.79×–1.89×` Backport) and hardware cycle reductions (`2.07×` Rattle, `1.85×` Backport) track the Gate P Amdahl predictions (`1.81×–1.89×` Rattle, `1.66×–1.72×` Backport) closely. The remaining ~43–45% of end-to-end CLI time sits in untouched `monitor_process` (Hann window + 3840-point KissFFT magnitude waterfall), WAV file loading, and per-file `decodewav` process startup; in a long-lived `aether-ft8` daemon decoding live 15 s cycles in-process (no per-slot process spawn), the decode share and speedup are slightly higher still.

## 4. Caveats & Scope

- **Scope of replaced functions:** Only `ftx_find_candidates` (Costas sync search), `ftx_decode_candidate` (LLR extraction, normalization, LDPC BP, CRC-14), `bp_decode`, and `ftx_compute_crc` are replaced. `monitor_process` (`kiss_fftr`), `load_wav`, and `ftx_message_decode` remain unmodified vendored C.
- **OSD disabled (matching AetherSDR's Linux host README build):** `aether-ft8` is built without `-DAETHER_WITH_OSD=1` (matching `tools/ft8-agent/README.md`). When AetherSDR's optional WSJT-X GPL-3 ordered-statistics decoder (`osd174_91`) is enabled (`AETHER_FT8_OSD > 0`), OSD runs on failed BP candidates and adds an unported second pass that reduces the BP share `f`.
- **Target architecture:** Rattle currently targets `x86_64-linux` with AVX2; AetherSDR's radio-hosted ARMv7/ARM64 deployments (`build.py`) cannot run the x86 AVX2 Rattle `.so`, though the pure-Rust Bucket-A algorithmic backport (`ft8_lib_gedk`, zero `unsafe`) is portable across architectures.

## 5. Reproduce

```bash
./dsp_flow/ft8_lib/downstream/aethersdr-ft8-agent/build
./dsp_flow/ft8_lib/downstream/aethersdr-ft8-agent/run --rounds 15
```

Full machine-readable measurements: [`results.json`](results.json).
