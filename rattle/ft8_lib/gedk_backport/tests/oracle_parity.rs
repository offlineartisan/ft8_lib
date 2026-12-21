use std::fs;
use std::path::PathBuf;

use ft8_lib_gedk::constants::*;
use ft8_lib_gedk::dsp::*;
use ft8_lib_gedk::ui::Ft8ModemView;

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

#[test]
fn gedk_ui_anchor() {
    let v = Ft8ModemView::default();
    assert_eq!(v.candidates_found, 140);
    assert_eq!(v.messages_decoded, 50);
}

#[test]
fn encode_and_crc_parity() {
    let payloads = read_oracle("inputs", "encode_payloads_4x10.bin");
    let crcs_raw = read_oracle("golden", "encode_crcs_4x16.bin");
    let ft8_golden = read_oracle("golden", "ft8_tones_4x79.bin");
    let ft4_golden = read_oracle("golden", "ft4_tones_4x105.bin");

    for i in 0..4 {
        let mut p = [0u8; 10];
        p.copy_from_slice(&payloads[i * 10..(i + 1) * 10]);
        let mut a91 = [0u8; FTX_LDPC_K_BYTES];
        ftx_add_crc(&p, &mut a91);
        let crc = ftx_extract_crc(&a91);
        let expected_crc = u16::from_le_bytes([crcs_raw[i * 2], crcs_raw[i * 2 + 1]]);
        assert_eq!(crc, expected_crc, "crc mismatch case {i}");

        let mut t8 = [0u8; FT8_NN];
        ft8_encode(&p, &mut t8);
        assert_eq!(&t8[..], &ft8_golden[i * FT8_NN..(i + 1) * FT8_NN], "ft8 tones case {i}");

        let mut t4 = [0u8; FT4_NN];
        ft4_encode(&p, &mut t4);
        assert_eq!(&t4[..], &ft4_golden[i * FT4_NN..(i + 1) * FT4_NN], "ft4 tones case {i}");
    }
}

#[test]
fn ldpc_direct_bp_and_sp_parity() {
    let llrs_all = read_f32_le(&read_oracle("inputs", "ldpc_llrs_4x174.f32.bin"));
    let bp_plain_g = read_oracle("golden", "ldpc_bp_plain_4x174.bin");
    let bp_ok_g = read_i32_le(&read_oracle("golden", "ldpc_bp_ok_4.i32.bin"));
    let sp_plain_g = read_oracle("golden", "ldpc_sp_plain_4x174.bin");
    let sp_ok_g = read_i32_le(&read_oracle("golden", "ldpc_sp_ok_4.i32.bin"));

    for c in 0..4 {
        let mut llr = [0.0f32; FTX_LDPC_N];
        llr.copy_from_slice(&llrs_all[c * FTX_LDPC_N..(c + 1) * FTX_LDPC_N]);

        let mut plain = [0u8; FTX_LDPC_N];
        let ok_bp = bp_decode(&llr, 25, &mut plain);
        assert_eq!(ok_bp, bp_ok_g[c], "bp_ok case {c}");
        assert_eq!(
            &plain[..],
            &bp_plain_g[c * FTX_LDPC_N..(c + 1) * FTX_LDPC_N],
            "bp_plain case {c}"
        );

        let mut plain_sp = [0u8; FTX_LDPC_N];
        let ok_sp = ldpc_decode(&llr, 25, &mut plain_sp);
        assert_eq!(ok_sp, sp_ok_g[c], "sp_ok case {c}");
        assert_eq!(
            &plain_sp[..],
            &sp_plain_g[c * FTX_LDPC_N..(c + 1) * FTX_LDPC_N],
            "sp_plain case {c}"
        );
    }
}

fn check_waterfall_pipeline(prefix: &str, max_cands: usize, expected_decoded: usize) {
    let meta = read_i32_le(&read_oracle("inputs", &format!("{prefix}_wf_meta.i32.bin")));
    let mag = read_oracle("inputs", &format!("{prefix}_wf_mag.u8.bin"));
    let cands_g = read_oracle("golden", &format!("{prefix}_cands.bin"));
    let decs_g = read_oracle("golden", &format!("{prefix}_decs.bin"));

    let wf = Waterfall {
        num_blocks: meta[0],
        num_bins: meta[1],
        time_osr: meta[2],
        freq_osr: meta[3],
        block_stride: meta[4],
        protocol: if meta[5] == 0 {
            Protocol::Ft4
        } else {
            Protocol::Ft8
        },
        mag: &mag,
    };

    let mut heap = vec![Candidate::default(); max_cands];
    let n_cands = ftx_find_candidates(&wf, &mut heap, 10);
    assert_eq!(n_cands * 8, cands_g.len(), "{prefix}: candidate count");

    let mut n_decoded = 0usize;
    for i in 0..n_cands {
        let cb = &cands_g[i * 8..(i + 1) * 8];
        let exp_cand = Candidate {
            score: i16::from_le_bytes([cb[0], cb[1]]),
            time_offset: i16::from_le_bytes([cb[2], cb[3]]),
            freq_offset: i16::from_le_bytes([cb[4], cb[5]]),
            time_sub: cb[6],
            freq_sub: cb[7],
        };
        assert_eq!(heap[i], exp_cand, "{prefix}: cand[{i}] mismatch");

        let mut payload = [0u8; 10];
        let (ok, st) = ftx_decode_candidate(&wf, &heap[i], 25, &mut payload);

        let db = &decs_g[i * 20..(i + 1) * 20];
        let exp_ok = db[0] != 0;
        let exp_crc_ext = u16::from_le_bytes([db[2], db[3]]);
        let exp_crc_calc = u16::from_le_bytes([db[4], db[5]]);
        let exp_ldpc_err = i16::from_le_bytes([db[6], db[7]]) as i32;
        assert_eq!(ok, exp_ok, "{prefix}: cand[{i}] decoded flag");
        assert_eq!(st.ldpc_errors, exp_ldpc_err, "{prefix}: cand[{i}] ldpc_errors");
        assert_eq!(st.crc_extracted, exp_crc_ext, "{prefix}: cand[{i}] crc_ext");
        assert_eq!(st.crc_calculated, exp_crc_calc, "{prefix}: cand[{i}] crc_calc");
        if ok {
            assert_eq!(&payload[..], &db[8..18], "{prefix}: cand[{i}] payload");
            n_decoded += 1;
        }
    }
    assert_eq!(n_decoded, expected_decoded, "{prefix}: decoded count");
}

#[test]
fn ft8_real_wav_waterfall_parity() {
    check_waterfall_pipeline("ft8_wav", 140, 50);
}

#[test]
fn ft4_synthetic_waterfall_parity() {
    check_waterfall_pipeline("ft4_syn", 20, 3);
}
