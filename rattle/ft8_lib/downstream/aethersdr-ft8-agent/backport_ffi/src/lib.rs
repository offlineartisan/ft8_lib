//! Pure-Rust C ABI staticlib wrapping `ft8_lib_gedk` (zero Rattle dependency).

use core::slice;
use ft8_lib_gedk::constants::FTX_LDPC_N;
use ft8_lib_gedk::dsp::{self, Candidate, Protocol, Waterfall};

#[repr(C)]
pub struct CftxCandidate {
    pub score: i16,
    pub time_offset: i16,
    pub freq_offset: i16,
    pub time_sub: u8,
    pub freq_sub: u8,
}

#[inline]
fn has_avx2() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        false
    }
}

#[no_mangle]
pub extern "C" fn ft8_backport_has_avx2() -> i32 {
    if has_avx2() { 1 } else { 0 }
}

#[no_mangle]
pub unsafe extern "C" fn ft8_backport_compute_crc(
    message: *const u8,
    num_bits: i32,
) -> i32 {
    if !has_avx2() || message.is_null() || num_bits < 0 || num_bits > 1024 {
        return -1;
    }
    let nbytes = ((num_bits + 7) / 8) as usize;
    let slice = slice::from_raw_parts(message, nbytes);
    dsp::ftx_compute_crc(slice, num_bits as usize) as i32
}

#[no_mangle]
pub unsafe extern "C" fn ft8_backport_bp_decode(
    codeword: *const f32,
    max_iters: i32,
    plain: *mut u8,
    ok: *mut i32,
) -> i32 {
    if !has_avx2() || codeword.is_null() || plain.is_null() || ok.is_null() || max_iters < 0 {
        return -1;
    }
    let cw: &[f32; FTX_LDPC_N] = &*(codeword as *const [f32; FTX_LDPC_N]);
    let pl: &mut [u8; FTX_LDPC_N] = &mut *(plain as *mut [u8; FTX_LDPC_N]);
    *ok = dsp::bp_decode(cw, max_iters, pl);
    0
}

#[no_mangle]
pub unsafe extern "C" fn ft8_backport_find_candidates(
    mag: *const u8,
    num_blocks: i32,
    num_bins: i32,
    time_osr: i32,
    freq_osr: i32,
    block_stride: i32,
    protocol: i32,
    num_candidates: i32,
    heap_out: *mut CftxCandidate,
    min_score: i32,
) -> i32 {
    if !has_avx2()
        || mag.is_null()
        || heap_out.is_null()
        || num_blocks <= 0
        || num_bins <= 0
        || time_osr <= 0
        || freq_osr <= 0
        || block_stride != time_osr * freq_osr * num_bins
        || num_candidates <= 0
    {
        return -1;
    }
    let proto = if protocol == 0 {
        Protocol::Ft4
    } else {
        Protocol::Ft8
    };
    let mag_len = (num_blocks as usize) * (block_stride as usize);
    let wf = Waterfall {
        num_blocks,
        num_bins,
        time_osr,
        freq_osr,
        block_stride,
        protocol: proto,
        mag: slice::from_raw_parts(mag, mag_len),
    };
    let mut heap = vec![Candidate::default(); num_candidates as usize];
    let n = dsp::ftx_find_candidates(&wf, &mut heap, min_score);
    let out = slice::from_raw_parts_mut(heap_out, n);
    for i in 0..n {
        out[i] = CftxCandidate {
            score: heap[i].score,
            time_offset: heap[i].time_offset,
            freq_offset: heap[i].freq_offset,
            time_sub: heap[i].time_sub,
            freq_sub: heap[i].freq_sub,
        };
    }
    n as i32
}

#[no_mangle]
pub unsafe extern "C" fn ft8_backport_decode_candidate(
    mag: *const u8,
    num_blocks: i32,
    num_bins: i32,
    time_osr: i32,
    freq_osr: i32,
    block_stride: i32,
    protocol: i32,
    cand: *const CftxCandidate,
    max_iterations: i32,
    payload_out: *mut u8,
    hash_out: *mut u16,
    ldpc_errors_out: *mut i32,
    crc_extracted_out: *mut u16,
    crc_calculated_out: *mut u16,
) -> i32 {
    if !has_avx2()
        || mag.is_null()
        || cand.is_null()
        || payload_out.is_null()
        || hash_out.is_null()
        || ldpc_errors_out.is_null()
        || crc_extracted_out.is_null()
        || crc_calculated_out.is_null()
        || num_blocks <= 0
        || num_bins <= 0
        || time_osr <= 0
        || freq_osr <= 0
        || block_stride != time_osr * freq_osr * num_bins
        || max_iterations < 0
    {
        return -1;
    }
    let proto = if protocol == 0 {
        Protocol::Ft4
    } else {
        Protocol::Ft8
    };
    let mag_len = (num_blocks as usize) * (block_stride as usize);
    let wf = Waterfall {
        num_blocks,
        num_bins,
        time_osr,
        freq_osr,
        block_stride,
        protocol: proto,
        mag: slice::from_raw_parts(mag, mag_len),
    };
    let c = &*cand;
    let rust_cand = Candidate {
        score: c.score,
        time_offset: c.time_offset,
        freq_offset: c.freq_offset,
        time_sub: c.time_sub,
        freq_sub: c.freq_sub,
    };
    let payload: &mut [u8; 10] = &mut *(payload_out as *mut [u8; 10]);
    let (ok, st) = dsp::ftx_decode_candidate(&wf, &rust_cand, max_iterations, payload);
    *ldpc_errors_out = st.ldpc_errors;
    *crc_extracted_out = st.crc_extracted;
    *crc_calculated_out = st.crc_calculated;
    if ok {
        *hash_out = st.crc_calculated;
        1
    } else {
        0
    }
}
