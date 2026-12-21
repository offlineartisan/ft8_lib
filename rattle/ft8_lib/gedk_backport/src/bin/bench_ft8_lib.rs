use std::env;
use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use ft8_lib_gedk::constants::*;
use ft8_lib_gedk::dsp::*;

fn read_oracle(sub: &str, file: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../oracle")
        .join(sub)
        .join(file);
    fs::read(&p).unwrap_or_else(|e| panic!("failed to read {}: {}", p.display(), e))
}

fn read_i32_le(bytes: &[u8]) -> Vec<i32> {
    bytes
        .chunks_exact(4)
        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn read_f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn bench_median_us<F: FnMut() -> u64>(warmup: usize, rounds: usize, iters: usize, mut f: F) -> f64 {
    for _ in 0..warmup {
        black_box(f());
    }
    let mut times = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let t0 = Instant::now();
        let mut acc = 0u64;
        for _ in 0..iters {
            acc = acc.wrapping_add(f());
        }
        let dt = t0.elapsed().as_secs_f64() * 1e6 / (iters as f64);
        black_box(acc);
        times.push(dt);
    }
    times.sort_by(|a, b| a.total_cmp(b));
    times[times.len() / 2]
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let rounds: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(21);

    let payloads = read_oracle("inputs", "encode_payloads_4x10.bin");
    let mut payload0 = [0u8; 10];
    payload0.copy_from_slice(&payloads[0..10]);
    let mut tones8 = [0u8; FT8_NN];
    let mut tones4 = [0u8; FT4_NN];

    let llrs_all = read_f32_le(&read_oracle("inputs", "ldpc_llrs_4x174.f32.bin"));
    let mut llr_weak = [0.0f32; FTX_LDPC_N];
    llr_weak.copy_from_slice(&llrs_all[2 * FTX_LDPC_N..3 * FTX_LDPC_N]);
    let mut llr_hard = [0.0f32; FTX_LDPC_N];
    llr_hard.copy_from_slice(&llrs_all[3 * FTX_LDPC_N..4 * FTX_LDPC_N]);
    let mut plain = [0u8; FTX_LDPC_N];

    let ft8_meta = read_i32_le(&read_oracle("inputs", "ft8_wav_wf_meta.i32.bin"));
    let ft8_mag = read_oracle("inputs", "ft8_wav_wf_mag.u8.bin");
    let ft8_wf = Waterfall {
        num_blocks: ft8_meta[0],
        num_bins: ft8_meta[1],
        time_osr: ft8_meta[2],
        freq_osr: ft8_meta[3],
        block_stride: ft8_meta[4],
        protocol: Protocol::Ft8,
        mag: &ft8_mag,
    };

    let ft4_meta = read_i32_le(&read_oracle("inputs", "ft4_syn_wf_meta.i32.bin"));
    let ft4_mag = read_oracle("inputs", "ft4_syn_wf_mag.u8.bin");
    let ft4_wf = Waterfall {
        num_blocks: ft4_meta[0],
        num_bins: ft4_meta[1],
        time_osr: ft4_meta[2],
        freq_osr: ft4_meta[3],
        block_stride: ft4_meta[4],
        protocol: Protocol::Ft4,
        mag: &ft4_mag,
    };

    let mut ft8_cands = vec![Candidate::default(); 140];
    let n_ft8 = ftx_find_candidates(&ft8_wf, &mut ft8_cands, 10);
    let mut ft4_cands = vec![Candidate::default(); 20];

    let t_encode_ft8 = bench_median_us(3, rounds, 2000, || {
        ft8_encode(black_box(&payload0), black_box(&mut tones8));
        tones8[78] as u64
    });

    let t_encode_ft4 = bench_median_us(3, rounds, 2000, || {
        ft4_encode(black_box(&payload0), black_box(&mut tones4));
        tones4[104] as u64
    });

    let t_bp_weak = bench_median_us(3, rounds, 100, || {
        let ok = bp_decode(black_box(&llr_weak), 25, black_box(&mut plain));
        (ok as u64) ^ plain[0] as u64
    });

    let t_bp_25iter = bench_median_us(3, rounds, 30, || {
        let ok = bp_decode(black_box(&llr_hard), 25, black_box(&mut plain));
        (ok as u64) ^ plain[0] as u64
    });

    let t_ft8_sync = bench_median_us(3, rounds, 5, || {
        let n = ftx_find_candidates(black_box(&ft8_wf), black_box(&mut ft8_cands), 10);
        (n as u64) ^ ft8_cands[0].score as u64
    });

    let t_ft4_sync = bench_median_us(3, rounds, 10, || {
        let n = ftx_find_candidates(black_box(&ft4_wf), black_box(&mut ft4_cands), 10);
        (n as u64) ^ ft4_cands[0].score as u64
    });

    let mut out_p = [0u8; 10];
    let t_ft8_dec_all = bench_median_us(2, rounds, 2, || {
        let mut cnt = 0u64;
        for c in &ft8_cands[..n_ft8] {
            let (ok, st) = ftx_decode_candidate(&ft8_wf, c, 25, &mut out_p);
            cnt += (ok as u64) + (st.ldpc_errors as u64);
        }
        cnt
    });

    let sum_us =
        t_encode_ft8 + t_encode_ft4 + t_bp_weak + t_bp_25iter + t_ft8_sync + t_ft4_sync + t_ft8_dec_all;

    println!("ft8_encode={t_encode_ft8:.3}");
    println!("ft4_encode={t_encode_ft4:.3}");
    println!("bp_decode_weak={t_bp_weak:.3}");
    println!("bp_decode_25iter={t_bp_25iter:.3}");
    println!("ft8_find_candidates_140={t_ft8_sync:.3}");
    println!("ft4_find_candidates_20={t_ft4_sync:.3}");
    println!("ft8_decode_140_cands={t_ft8_dec_all:.3}");
    println!("end_to_end_sum={sum_us:.3}");
}
