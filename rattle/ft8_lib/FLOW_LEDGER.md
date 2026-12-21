# Rattle DSP Flow Ledger — `ft8_lib`

- **Upstream:** `kgoba/ft8_lib` (commit `9fec6ca39886edbf96f4f5e71edc76da5074e871`), MIT
- **Target hardware:** `x86_64-linux`
- **Locked numerical contract:** **Regime A + B** (`0` differing bytes/bits, exact candidate scores & heap order, exact `ldpc_errors` and CRC-14) across `ft8_encode`, `ft4_encode`, `ftx_compute_crc`, `bp_decode`, `ldpc_decode`, `ftx_find_candidates`, and `ftx_decode_candidate`.

## Stage 1 — Oracle Freeze
- **Status:** `done` (lead coordinator)
- **Upstream test baseline:** `test_ft8` exited `0` (all standard & non-standard callsign/message tests passed).
- **Build:** `gcc -O2 -fno-fast-math -DHAVE_STPCPY -lm` (`GCC 16.2.1`).
- **Fixtures:** 17 deterministic SHA-256 fixtures under `dsp_flow/ft8_lib/oracle/` (`manifest.json`, `sha256sums.txt`), including real 20m HF FT8 recording (`20m_busy/test_01.wav`: 140 candidates, 50 decoded stations) and synthetic FT4 waterfall (20 candidates, 3 decoded), verified 0-byte diff across 2 runs.

## Stage 2 — GEDK Pure-Rust Port
- **Status:** `done` (lead coordinator)
- **Workspace:** `dsp_flow/ft8_lib/gedk_app/` (`ft8_lib_gedk`, standalone `[workspace]`, `default = []` / `rattle = []`, zero extra crates.io deps, `--offline --release`, `0` warnings in `ft8_lib_gedk`).
- **Parity:** `5/5` tests passed (`0` differing bytes/bits across all 17 frozen fixtures, all 140 FT8 candidates & 50 decoded stations, and all 20 FT4 candidates & 3 decoded frames).
- **Snapshot:** `gedk_app/orig_snapshot/dsp.rs` (`cmp -s` verified).
- **Pinned baseline (`taskset -c 0`, 15 rounds):**
  - `ft8_encode = 0.352 us`
  - `ft4_encode = 0.351 us`
  - `bp_decode_weak = 12.688 us`
  - `bp_decode_25iter = 62.262 us`
  - `ft8_find_candidates_140 = 2706.722 us`
  - `ft4_find_candidates_20 = 608.272 us`
  - `ft8_decode_140_cands = 6468.138 us`
  - `end_to_end_sum = 9858.786 us`

## Stage 3 — Proved Rattle Baseline
- **Status:** `done`
- **Crate:** `prototypes/ft8_lib/base/` (`ft8_lib_base`, `#![total]`, `proved = True`, 0 forbidden tokens; `//ft8_lib/base:ft8_lib_base_test` PASSED).
- **Mechanized proofs:** `Ft8Theorems.antt` (`nat_mul_add`, `get_elem?-eq-get_or`, CRC-14 / LDPC / Costas invariants).

## Stage 4 — Proved Rattle Optimization
- **Status:** `done`
- **Crate:** `prototypes/ft8_lib/opt/` (`ft8_lib_opt`, `#![total]`, `proved = True`, 0 forbidden tokens; `//ft8_lib/opt:ft8_lib_opt_test` PASSED) + C ABI bridge `prototypes/ft8_lib/` (`libft8_lib_rattle.so`, `o3 = True`, `whole_program = True`, `-fuse-ld=bfd`).
- **Optimizations proved (`Ft8OptTheorems.antt`):** hoisted Costas tap table & branchless 4-neighbor `i16x16` (`costas_tap_branchless_eq`), exact signed `i32x8` reciprocal shift-21 division (`costas_muldiv21_exact` + `costas_muldiv21_i32_safe`), SoA `tov_soa`/`toc_soa` with degree-6 `1.0f32` padding (`bp_deg6_pad_identity_q`), prefix-reused `f32x8` `fast_tanh`/`fast_atanh` (`bp_prefix_reuse_eq_q`), shared-pair `u8` max4/max2 LLR (`llr_u8_diff_exact_q`), 256-entry CRC-14 byte LUT, 64-bit `parity64`.
- **Planted bugs rejected & restored:** (1) `ftx_compute_crc_base` mask `16383 -> 32767` rejected by prover; (2) `ft8_sync_scores_row_opt` loop bound `m < 3 -> m < 4` rejected by prover.
- **`objdump -d` audit:** `0` `ud2` across all hot kernels (`ft8_sync_scores_row_opt`: `101` `%ymm`, `ft4_sync_scores_row_opt`: `96` `%ymm`, `bp_step_d_opt`: `138` `%ymm`, `bp_step_c_opt`: `70` `%ymm`, `normalize_log174_opt`: `64` `%ymm`).

## Stage 5 — Backport & 3-Way Benchmark
- **Status:** `done`
- **Pure-Rust backport:** `dsp_flow/ft8_lib/gedk_app/src/dsp.rs` (`0` `unsafe`, `0` warnings, zero Rattle dep in default build, `5/5` parity tests passing at exact `0` diff bytes / `0 ULP`).
- **15-round pinned CPU-0 medians (`dsp_flow/ft8_lib/bench/{timings.csv,run.json}`):**
  - `ft8_find_candidates_140`: `2584.50 -> 133.84 us` (**`19.31×`** Rattle) / `251.08 us` (**`10.29×`** backport, `95.2%` capture)
  - `ft4_find_candidates_20`: `573.78 -> 48.46 us` (**`11.84×`** Rattle) / `75.87 us` (**`7.56×`** backport, `94.8%` capture)
  - `ft8_decode_140_cands`: `6421.21 -> 1592.22 us` (**`4.03×`** Rattle) / `2301.52 us` (**`2.79×`** backport, `85.3%` capture)
  - `bp_decode_25iter`: `60.19 -> 16.15 us` (**`3.73×`** Rattle) / `23.09 us` (**`2.61×`** backport, `84.3%` capture)
  - `end_to_end_sum`: `9646.83 -> 1793.10 us` (**`5.38×`** Rattle) / `2658.88 us` (**`3.63×`** backport, `89.0%` capture)

## Stage 6 — Final Check
- **Status:** `done` (`./dsp_flow/ft8_lib/check` exited `0`, verified by lead audit).
