//! C ABI bridge to proved `ft8_lib` Regime A + B Rattle kernels (`libft8_lib_rattle.so`).

#[cfg(feature = "rattle")]
use crate::constants::*;
#[cfg(feature = "rattle")]
use crate::dsp::{Candidate, Protocol, Waterfall};
#[cfg(feature = "rattle")]
use std::cell::RefCell;
#[cfg(feature = "rattle")]
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RattleMode {
    Rust,
    Base,
    Opt,
    All,
}

#[cfg(feature = "rattle")]
#[inline]
pub fn mode() -> RattleMode {
    static MODE: OnceLock<RattleMode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("FT8_LIB_RATTLE").as_deref() {
        Ok("rust") => RattleMode::Rust,
        Ok("base") => RattleMode::Base,
        Ok("opt") => RattleMode::Opt,
        Ok("all") | Err(_) => RattleMode::All,
        _ => RattleMode::All,
    })
}

#[cfg(not(feature = "rattle"))]
#[inline(always)]
pub fn mode() -> RattleMode {
    RattleMode::Rust
}

#[cfg(feature = "rattle")]
struct Ft8RattleTables {
    nm_flat: [u8; 581],
    mn_flat: [u8; 522],
    gen_flat: [u8; 996],
    gen_lo: [u64; 83],
    gen_hi: [u32; 83],
    crc14_lut: [u16; 256],
    nm_pad: [u8; 581],
    edge_to_toc: [u16; 528],
    toc_to_tov: [u16; 616],
}

#[cfg(feature = "rattle")]
fn tables() -> &'static Ft8RattleTables {
    static TABLES: OnceLock<Ft8RattleTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut nm_flat = [0u8; 581];
        for m in 0..FTX_LDPC_M {
            for j in 0..7 {
                nm_flat[m * 7 + j] = FTX_LDPC_NM[m][j];
            }
        }
        let mut mn_flat = [0u8; 522];
        for n in 0..FTX_LDPC_N {
            for j in 0..3 {
                mn_flat[n * 3 + j] = FTX_LDPC_MN[n][j];
            }
        }
        let mut gen_flat = [0u8; 996];
        let mut gen_lo = [0u64; 83];
        let mut gen_hi = [0u32; 83];
        for i in 0..FTX_LDPC_M {
            let row = &FTX_LDPC_GENERATOR[i];
            for j in 0..FTX_LDPC_K_BYTES {
                gen_flat[i * FTX_LDPC_K_BYTES + j] = row[j];
            }
            gen_lo[i] = u64::from_le_bytes([
                row[0], row[1], row[2], row[3], row[4], row[5], row[6], row[7],
            ]);
            gen_hi[i] = u32::from_le_bytes([row[8], row[9], row[10], row[11]]);
        }
        let mut crc14_lut = [0u16; 256];
        for byte in 0..256u16 {
            let mut rem = byte << 6;
            for _ in 0..8 {
                if (rem & 0x2000) != 0 {
                    rem = (rem << 1) ^ FT8_CRC_POLYNOMIAL;
                } else {
                    rem <<= 1;
                }
            }
            crc14_lut[byte as usize] = rem & 0x3FFF;
        }
        let mut nm_pad = [174u8; 581];
        let mut edge_to_toc = [616u16; 528];
        let mut toc_to_tov = [528u16; 616];
        for m in 0..FTX_LDPC_M {
            let nr = FTX_LDPC_NUM_ROWS[m] as usize;
            for n_idx in 0..nr {
                let n = (FTX_LDPC_NM[m][n_idx] as usize) - 1;
                nm_pad[m * 7 + n_idx] = n as u8;
                let mut found_mi = None;
                for m_idx in 0..3 {
                    if (FTX_LDPC_MN[n][m_idx] as usize) - 1 == m {
                        found_mi = Some(m_idx);
                        break;
                    }
                }
                let m_idx = found_mi.expect("valid LDPC Tanner graph edge");
                let toc_idx = (m / 8) * 56 + n_idx * 8 + (m % 8);
                let tov_idx = m_idx * 176 + n;
                edge_to_toc[tov_idx] = toc_idx as u16;
                toc_to_tov[toc_idx] = tov_idx as u16;
            }
        }
        Ft8RattleTables {
            nm_flat,
            mn_flat,
            gen_flat,
            gen_lo,
            gen_hi,
            crc14_lut,
            nm_pad,
            edge_to_toc,
            toc_to_tov,
        }
    })
}

#[cfg(feature = "rattle")]
struct BpScratch {
    log174: [f32; 174],
    cw_pad: [f32; 176],
    tov_soa: [f32; 529],
    toc_soa: [f32; 617],
    tmp_c: [f32; 529],
    tmp_v: [f32; 617],
    plain_pad: [u8; 176],
    tov_base: [f32; 522],
    toc_base: [f32; 581],
}

#[cfg(feature = "rattle")]
impl Default for BpScratch {
    fn default() -> Self {
        Self {
            log174: [0.0; 174],
            cw_pad: [0.0; 176],
            tov_soa: [0.0; 529],
            toc_soa: [0.0; 617],
            tmp_c: [0.0; 529],
            tmp_v: [0.0; 617],
            plain_pad: [0; 176],
            tov_base: [0.0; 522],
            toc_base: [0.0; 581],
        }
    }
}

#[cfg(feature = "rattle")]
thread_local! {
    static SCRATCH: RefCell<BpScratch> = RefCell::new(BpScratch::default());
}

#[cfg(feature = "rattle")]
unsafe extern "C" {
    fn ft8_lib_rattle_compute_crc_base(
        message_ptr: *const u8,
        message_len: usize,
        num_bits: usize,
    ) -> u16;

    fn ft8_lib_rattle_compute_crc_opt(
        message_ptr: *const u8,
        message_len: usize,
        crc14_lut_ptr: *const u16,
        crc14_lut_len: usize,
        num_bits: usize,
    ) -> u16;

    fn ft8_lib_rattle_encode174_base(
        message_ptr: *const u8,
        message_len: usize,
        generator_ptr: *const u8,
        generator_len: usize,
        codeword_ptr: *mut u8,
        codeword_len: usize,
    );

    fn ft8_lib_rattle_ft8_encode_opt(
        payload_ptr: *const u8,
        payload_len: usize,
        crc14_lut_ptr: *const u16,
        crc14_lut_len: usize,
        gen_lo_ptr: *const u64,
        gen_lo_len: usize,
        gen_hi_ptr: *const u32,
        gen_hi_len: usize,
        tones_ptr: *mut u8,
        tones_len: usize,
    );

    fn ft8_lib_rattle_ft4_encode_opt(
        payload_ptr: *const u8,
        payload_len: usize,
        crc14_lut_ptr: *const u16,
        crc14_lut_len: usize,
        gen_lo_ptr: *const u64,
        gen_lo_len: usize,
        gen_hi_ptr: *const u32,
        gen_hi_len: usize,
        tones_ptr: *mut u8,
        tones_len: usize,
    );

    fn ft8_lib_rattle_bp_decode_base(
        codeword_ptr: *const f32,
        codeword_len: usize,
        nm_ptr: *const u8,
        nm_len: usize,
        mn_ptr: *const u8,
        mn_len: usize,
        num_rows_ptr: *const u8,
        num_rows_len: usize,
        tov_ptr: *mut f32,
        tov_len: usize,
        toc_ptr: *mut f32,
        toc_len: usize,
        max_iters: i32,
        plain_ptr: *mut u8,
        plain_len: usize,
    ) -> i32;

    fn ft8_lib_rattle_ldpc_decode_base(
        codeword_ptr: *const f32,
        codeword_len: usize,
        nm_ptr: *const u8,
        nm_len: usize,
        mn_ptr: *const u8,
        mn_len: usize,
        num_rows_ptr: *const u8,
        num_rows_len: usize,
        m_buf_ptr: *mut f32,
        m_buf_len: usize,
        e_buf_ptr: *mut f32,
        e_buf_len: usize,
        max_iters: i32,
        plain_ptr: *mut u8,
        plain_len: usize,
    ) -> i32;

    fn ft8_lib_rattle_ft8_sync_scores_row_base(
        mag_ptr: *const u8,
        mag_len: usize,
        num_blocks: usize,
        num_bins: usize,
        time_osr: usize,
        freq_osr: usize,
        time_sub: usize,
        freq_sub: usize,
        time_offset: i32,
        scores_ptr: *mut i16,
        scores_len: usize,
    ) -> usize;

    fn ft8_lib_rattle_ft4_sync_scores_row_base(
        mag_ptr: *const u8,
        mag_len: usize,
        num_blocks: usize,
        num_bins: usize,
        time_osr: usize,
        freq_osr: usize,
        time_sub: usize,
        freq_sub: usize,
        time_offset: i32,
        scores_ptr: *mut i16,
        scores_len: usize,
    ) -> usize;

    fn ft8_lib_rattle_ft8_extract_norm_base(
        mag_ptr: *const u8,
        mag_len: usize,
        num_blocks: usize,
        num_bins: usize,
        time_osr: usize,
        freq_osr: usize,
        time_sub: usize,
        freq_sub: usize,
        time_offset: i32,
        freq_offset: usize,
        log174_ptr: *mut f32,
        log174_len: usize,
    );

    fn ft8_lib_rattle_ft4_extract_norm_base(
        mag_ptr: *const u8,
        mag_len: usize,
        num_blocks: usize,
        num_bins: usize,
        time_osr: usize,
        freq_osr: usize,
        time_sub: usize,
        freq_sub: usize,
        time_offset: i32,
        freq_offset: usize,
        log174_ptr: *mut f32,
        log174_len: usize,
    );

    fn ft8_lib_rattle_ft8_sync_scores_row_opt(
        mag_ptr: *const u8,
        mag_len: usize,
        num_blocks: usize,
        num_bins: usize,
        time_osr: usize,
        freq_osr: usize,
        time_sub: usize,
        freq_sub: usize,
        time_offset: i32,
        scores_ptr: *mut i16,
        scores_len: usize,
    ) -> usize;

    fn ft8_lib_rattle_ft4_sync_scores_row_opt(
        mag_ptr: *const u8,
        mag_len: usize,
        num_blocks: usize,
        num_bins: usize,
        time_osr: usize,
        freq_osr: usize,
        time_sub: usize,
        freq_sub: usize,
        time_offset: i32,
        scores_ptr: *mut i16,
        scores_len: usize,
    ) -> usize;

    fn ft8_lib_rattle_bp_decode_opt(
        codeword_ptr: *const f32,
        codeword_len: usize,
        nm_pad_ptr: *const u8,
        nm_pad_len: usize,
        edge_to_toc_ptr: *const u16,
        edge_to_toc_len: usize,
        toc_to_tov_ptr: *const u16,
        toc_to_tov_len: usize,
        cw_pad_ptr: *mut f32,
        cw_pad_len: usize,
        tov_soa_ptr: *mut f32,
        tov_soa_len: usize,
        toc_soa_ptr: *mut f32,
        toc_soa_len: usize,
        tmp_c_ptr: *mut f32,
        tmp_c_len: usize,
        tmp_v_ptr: *mut f32,
        tmp_v_len: usize,
        plain_pad_ptr: *mut u8,
        plain_pad_len: usize,
        max_iters: i32,
    ) -> i32;

    fn ft8_lib_rattle_ft4_extract_norm_opt(
        mag_ptr: *const u8,
        mag_len: usize,
        num_blocks: usize,
        num_bins: usize,
        time_osr: usize,
        freq_osr: usize,
        time_sub: usize,
        freq_sub: usize,
        time_offset: i32,
        freq_offset: usize,
        log174_ptr: *mut f32,
        log174_len: usize,
    );

    fn ft8_lib_rattle_ft8_decode_candidate_opt(
        mag_ptr: *const u8,
        mag_len: usize,
        num_blocks: usize,
        num_bins: usize,
        time_osr: usize,
        freq_osr: usize,
        time_sub: usize,
        freq_sub: usize,
        time_offset: i32,
        freq_offset: usize,
        nm_pad_ptr: *const u8,
        nm_pad_len: usize,
        edge_to_toc_ptr: *const u16,
        edge_to_toc_len: usize,
        toc_to_tov_ptr: *const u16,
        toc_to_tov_len: usize,
        log174_ptr: *mut f32,
        log174_len: usize,
        cw_pad_ptr: *mut f32,
        cw_pad_len: usize,
        tov_soa_ptr: *mut f32,
        tov_soa_len: usize,
        toc_soa_ptr: *mut f32,
        toc_soa_len: usize,
        tmp_c_ptr: *mut f32,
        tmp_c_len: usize,
        tmp_v_ptr: *mut f32,
        tmp_v_len: usize,
        plain_pad_ptr: *mut u8,
        plain_pad_len: usize,
        max_iters: i32,
    ) -> i32;
}

#[cfg(feature = "rattle")]
#[inline]
pub fn try_compute_crc(message: &[u8], num_bits: usize) -> Option<u16> {
    let m = mode();
    if m == RattleMode::Rust || num_bits > 1024 || (num_bits + 7) / 8 > message.len() {
        return None;
    }
    Some(match m {
        RattleMode::Base => unsafe {
            ft8_lib_rattle_compute_crc_base(message.as_ptr(), message.len(), num_bits)
        },
        RattleMode::Opt | RattleMode::All => {
            let tbl = tables();
            unsafe {
                ft8_lib_rattle_compute_crc_opt(
                    message.as_ptr(),
                    message.len(),
                    tbl.crc14_lut.as_ptr(),
                    tbl.crc14_lut.len(),
                    num_bits,
                )
            }
        }
        RattleMode::Rust => unreachable!(),
    })
}

#[cfg(feature = "rattle")]
#[inline]
pub fn try_encode174(message: &[u8; FTX_LDPC_K_BYTES], codeword: &mut [u8; FTX_LDPC_N_BYTES]) -> bool {
    if mode() == RattleMode::Rust {
        return false;
    }
    let tbl = tables();
    unsafe {
        ft8_lib_rattle_encode174_base(
            message.as_ptr(),
            message.len(),
            tbl.gen_flat.as_ptr(),
            tbl.gen_flat.len(),
            codeword.as_mut_ptr(),
            codeword.len(),
        );
    }
    true
}

#[cfg(feature = "rattle")]
#[inline]
pub fn try_ft8_encode(payload: &[u8; 10], tones: &mut [u8; FT8_NN]) -> bool {
    let m = mode();
    if !matches!(m, RattleMode::Opt | RattleMode::All) {
        return false;
    }
    let tbl = tables();
    unsafe {
        ft8_lib_rattle_ft8_encode_opt(
            payload.as_ptr(),
            payload.len(),
            tbl.crc14_lut.as_ptr(),
            tbl.crc14_lut.len(),
            tbl.gen_lo.as_ptr(),
            tbl.gen_lo.len(),
            tbl.gen_hi.as_ptr(),
            tbl.gen_hi.len(),
            tones.as_mut_ptr(),
            tones.len(),
        );
    }
    true
}

#[cfg(feature = "rattle")]
#[inline]
pub fn try_ft4_encode(payload: &[u8; 10], tones: &mut [u8; FT4_NN]) -> bool {
    let m = mode();
    if !matches!(m, RattleMode::Opt | RattleMode::All) {
        return false;
    }
    let tbl = tables();
    unsafe {
        ft8_lib_rattle_ft4_encode_opt(
            payload.as_ptr(),
            payload.len(),
            tbl.crc14_lut.as_ptr(),
            tbl.crc14_lut.len(),
            tbl.gen_lo.as_ptr(),
            tbl.gen_lo.len(),
            tbl.gen_hi.as_ptr(),
            tbl.gen_hi.len(),
            tones.as_mut_ptr(),
            tones.len(),
        );
    }
    true
}

#[cfg(feature = "rattle")]
#[inline]
pub fn try_bp_decode(
    codeword: &[f32; FTX_LDPC_N],
    max_iters: i32,
    plain: &mut [u8; FTX_LDPC_N],
) -> Option<i32> {
    let m = mode();
    if m == RattleMode::Rust || max_iters < 0 || max_iters > 1000 {
        return None;
    }
    let tbl = tables();
    Some(SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        match m {
            RattleMode::Rust => unreachable!(),
            RattleMode::Base => unsafe {
                ft8_lib_rattle_bp_decode_base(
                    codeword.as_ptr(),
                    codeword.len(),
                    tbl.nm_flat.as_ptr(),
                    tbl.nm_flat.len(),
                    tbl.mn_flat.as_ptr(),
                    tbl.mn_flat.len(),
                    FTX_LDPC_NUM_ROWS.as_ptr(),
                    FTX_LDPC_NUM_ROWS.len(),
                    sc.tov_base.as_mut_ptr(),
                    sc.tov_base.len(),
                    sc.toc_base.as_mut_ptr(),
                    sc.toc_base.len(),
                    max_iters,
                    plain.as_mut_ptr(),
                    plain.len(),
                )
            },
            RattleMode::Opt | RattleMode::All => {
                let err = unsafe {
                    ft8_lib_rattle_bp_decode_opt(
                        codeword.as_ptr(),
                        codeword.len(),
                        tbl.nm_pad.as_ptr(),
                        tbl.nm_pad.len(),
                        tbl.edge_to_toc.as_ptr(),
                        tbl.edge_to_toc.len(),
                        tbl.toc_to_tov.as_ptr(),
                        tbl.toc_to_tov.len(),
                        sc.cw_pad.as_mut_ptr(),
                        sc.cw_pad.len(),
                        sc.tov_soa.as_mut_ptr(),
                        sc.tov_soa.len(),
                        sc.toc_soa.as_mut_ptr(),
                        sc.toc_soa.len(),
                        sc.tmp_c.as_mut_ptr(),
                        sc.tmp_c.len(),
                        sc.tmp_v.as_mut_ptr(),
                        sc.tmp_v.len(),
                        sc.plain_pad.as_mut_ptr(),
                        sc.plain_pad.len(),
                        max_iters,
                    )
                };
                plain.copy_from_slice(&sc.plain_pad[..FTX_LDPC_N]);
                err
            }
        }
    }))
}

#[cfg(feature = "rattle")]
#[inline]
pub fn try_ldpc_decode(
    codeword: &[f32; FTX_LDPC_N],
    max_iters: i32,
    plain: &mut [u8; FTX_LDPC_N],
) -> Option<i32> {
    if mode() == RattleMode::Rust || max_iters < 0 || max_iters > 1000 {
        return None;
    }
    let tbl = tables();
    let mut m_buf = vec![0.0f32; FTX_LDPC_M * FTX_LDPC_N];
    let mut e_buf = vec![0.0f32; FTX_LDPC_M * FTX_LDPC_N];
    Some(unsafe {
        ft8_lib_rattle_ldpc_decode_base(
            codeword.as_ptr(),
            codeword.len(),
            tbl.nm_flat.as_ptr(),
            tbl.nm_flat.len(),
            tbl.mn_flat.as_ptr(),
            tbl.mn_flat.len(),
            FTX_LDPC_NUM_ROWS.as_ptr(),
            FTX_LDPC_NUM_ROWS.len(),
            m_buf.as_mut_ptr(),
            m_buf.len(),
            e_buf.as_mut_ptr(),
            e_buf.len(),
            max_iters,
            plain.as_mut_ptr(),
            plain.len(),
        )
    })
}

#[cfg(feature = "rattle")]
#[inline]
fn wf_fits_rattle(wf: &Waterfall<'_>) -> bool {
    let min_bins = match wf.protocol {
        Protocol::Ft4 => 4,
        Protocol::Ft8 => 8,
    };
    wf.num_blocks > 0
        && wf.num_blocks < 4096
        && wf.num_bins >= min_bins
        && wf.num_bins < 4096
        && wf.time_osr > 0
        && wf.time_osr <= 16
        && wf.freq_osr > 0
        && wf.freq_osr <= 16
        && wf.block_stride == wf.time_osr * wf.freq_osr * wf.num_bins
        && (wf.num_blocks as usize) * (wf.block_stride as usize) <= wf.mag.len()
}

#[cfg(feature = "rattle")]
#[inline]
pub fn try_sync_scores_row(
    wf: &Waterfall<'_>,
    time_sub: usize,
    freq_sub: usize,
    time_offset: i32,
    scores: &mut [i16],
) -> Option<usize> {
    let m = mode();
    if m == RattleMode::Rust
        || !wf_fits_rattle(wf)
        || time_sub >= wf.time_osr as usize
        || freq_sub >= wf.freq_osr as usize
        || time_offset < -100
        || time_offset > 100
    {
        return None;
    }
    let nb = wf.num_blocks as usize;
    let nf = wf.num_bins as usize;
    let tosr = wf.time_osr as usize;
    let fosr = wf.freq_osr as usize;
    let min_scores = match wf.protocol {
        Protocol::Ft4 => nf - 3,
        Protocol::Ft8 => nf - 7,
    };
    if scores.len() < min_scores {
        return None;
    }
    Some(match (wf.protocol, m) {
        (Protocol::Ft8, RattleMode::Base) => unsafe {
            ft8_lib_rattle_ft8_sync_scores_row_base(
                wf.mag.as_ptr(),
                wf.mag.len(),
                nb,
                nf,
                tosr,
                fosr,
                time_sub,
                freq_sub,
                time_offset,
                scores.as_mut_ptr(),
                scores.len(),
            )
        },
        (Protocol::Ft4, RattleMode::Base) => unsafe {
            ft8_lib_rattle_ft4_sync_scores_row_base(
                wf.mag.as_ptr(),
                wf.mag.len(),
                nb,
                nf,
                tosr,
                fosr,
                time_sub,
                freq_sub,
                time_offset,
                scores.as_mut_ptr(),
                scores.len(),
            )
        },
        (Protocol::Ft8, RattleMode::Opt | RattleMode::All) => unsafe {
            ft8_lib_rattle_ft8_sync_scores_row_opt(
                wf.mag.as_ptr(),
                wf.mag.len(),
                nb,
                nf,
                tosr,
                fosr,
                time_sub,
                freq_sub,
                time_offset,
                scores.as_mut_ptr(),
                scores.len(),
            )
        },
        (Protocol::Ft4, RattleMode::Opt | RattleMode::All) => unsafe {
            ft8_lib_rattle_ft4_sync_scores_row_opt(
                wf.mag.as_ptr(),
                wf.mag.len(),
                nb,
                nf,
                tosr,
                fosr,
                time_sub,
                freq_sub,
                time_offset,
                scores.as_mut_ptr(),
                scores.len(),
            )
        },
        (_, RattleMode::Rust) => unreachable!(),
    })
}

#[cfg(feature = "rattle")]
#[inline]
pub fn try_decode_candidate_ldpc(
    wf: &Waterfall<'_>,
    cand: &Candidate,
    max_iters: i32,
    plain: &mut [u8; FTX_LDPC_N],
) -> Option<i32> {
    let m = mode();
    if m == RattleMode::Rust
        || !wf_fits_rattle(wf)
        || max_iters < 0
        || max_iters > 1000
        || cand.time_offset < -100
        || cand.time_offset > 100
        || cand.freq_offset < 0
    {
        return None;
    }
    let nb = wf.num_blocks as usize;
    let nf = wf.num_bins as usize;
    let tosr = wf.time_osr as usize;
    let fosr = wf.freq_osr as usize;
    let tsub = cand.time_sub as usize;
    let fsub = cand.freq_sub as usize;
    let foff = cand.freq_offset as usize;
    let tones = match wf.protocol {
        Protocol::Ft4 => 4,
        Protocol::Ft8 => 8,
    };
    if tsub >= tosr || fsub >= fosr || foff + tones > nf {
        return None;
    }
    let tbl = tables();
    Some(SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        match (wf.protocol, m) {
            (Protocol::Ft8, RattleMode::Opt | RattleMode::All) => {
                let err = unsafe {
                    ft8_lib_rattle_ft8_decode_candidate_opt(
                        wf.mag.as_ptr(),
                        wf.mag.len(),
                        nb,
                        nf,
                        tosr,
                        fosr,
                        tsub,
                        fsub,
                        cand.time_offset as i32,
                        foff,
                        tbl.nm_pad.as_ptr(),
                        tbl.nm_pad.len(),
                        tbl.edge_to_toc.as_ptr(),
                        tbl.edge_to_toc.len(),
                        tbl.toc_to_tov.as_ptr(),
                        tbl.toc_to_tov.len(),
                        sc.log174.as_mut_ptr(),
                        sc.log174.len(),
                        sc.cw_pad.as_mut_ptr(),
                        sc.cw_pad.len(),
                        sc.tov_soa.as_mut_ptr(),
                        sc.tov_soa.len(),
                        sc.toc_soa.as_mut_ptr(),
                        sc.toc_soa.len(),
                        sc.tmp_c.as_mut_ptr(),
                        sc.tmp_c.len(),
                        sc.tmp_v.as_mut_ptr(),
                        sc.tmp_v.len(),
                        sc.plain_pad.as_mut_ptr(),
                        sc.plain_pad.len(),
                        max_iters,
                    )
                };
                plain.copy_from_slice(&sc.plain_pad[..FTX_LDPC_N]);
                err
            }
            (Protocol::Ft4, RattleMode::Opt | RattleMode::All) => {
                unsafe {
                    ft8_lib_rattle_ft4_extract_norm_opt(
                        wf.mag.as_ptr(),
                        wf.mag.len(),
                        nb,
                        nf,
                        tosr,
                        fosr,
                        tsub,
                        fsub,
                        cand.time_offset as i32,
                        foff,
                        sc.log174.as_mut_ptr(),
                        sc.log174.len(),
                    );
                }
                let err = unsafe {
                    ft8_lib_rattle_bp_decode_opt(
                        sc.log174.as_ptr(),
                        sc.log174.len(),
                        tbl.nm_pad.as_ptr(),
                        tbl.nm_pad.len(),
                        tbl.edge_to_toc.as_ptr(),
                        tbl.edge_to_toc.len(),
                        tbl.toc_to_tov.as_ptr(),
                        tbl.toc_to_tov.len(),
                        sc.cw_pad.as_mut_ptr(),
                        sc.cw_pad.len(),
                        sc.tov_soa.as_mut_ptr(),
                        sc.tov_soa.len(),
                        sc.toc_soa.as_mut_ptr(),
                        sc.toc_soa.len(),
                        sc.tmp_c.as_mut_ptr(),
                        sc.tmp_c.len(),
                        sc.tmp_v.as_mut_ptr(),
                        sc.tmp_v.len(),
                        sc.plain_pad.as_mut_ptr(),
                        sc.plain_pad.len(),
                        max_iters,
                    )
                };
                plain.copy_from_slice(&sc.plain_pad[..FTX_LDPC_N]);
                err
            }
            (Protocol::Ft8, RattleMode::Base) => unsafe {
                ft8_lib_rattle_ft8_extract_norm_base(
                    wf.mag.as_ptr(),
                    wf.mag.len(),
                    nb,
                    nf,
                    tosr,
                    fosr,
                    tsub,
                    fsub,
                    cand.time_offset as i32,
                    foff,
                    sc.log174.as_mut_ptr(),
                    sc.log174.len(),
                );
                ft8_lib_rattle_bp_decode_base(
                    sc.log174.as_ptr(),
                    sc.log174.len(),
                    tbl.nm_flat.as_ptr(),
                    tbl.nm_flat.len(),
                    tbl.mn_flat.as_ptr(),
                    tbl.mn_flat.len(),
                    FTX_LDPC_NUM_ROWS.as_ptr(),
                    FTX_LDPC_NUM_ROWS.len(),
                    sc.tov_base.as_mut_ptr(),
                    sc.tov_base.len(),
                    sc.toc_base.as_mut_ptr(),
                    sc.toc_base.len(),
                    max_iters,
                    plain.as_mut_ptr(),
                    plain.len(),
                )
            },
            (Protocol::Ft4, RattleMode::Base) => unsafe {
                ft8_lib_rattle_ft4_extract_norm_base(
                    wf.mag.as_ptr(),
                    wf.mag.len(),
                    nb,
                    nf,
                    tosr,
                    fosr,
                    tsub,
                    fsub,
                    cand.time_offset as i32,
                    foff,
                    sc.log174.as_mut_ptr(),
                    sc.log174.len(),
                );
                ft8_lib_rattle_bp_decode_base(
                    sc.log174.as_ptr(),
                    sc.log174.len(),
                    tbl.nm_flat.as_ptr(),
                    tbl.nm_flat.len(),
                    tbl.mn_flat.as_ptr(),
                    tbl.mn_flat.len(),
                    FTX_LDPC_NUM_ROWS.as_ptr(),
                    FTX_LDPC_NUM_ROWS.len(),
                    sc.tov_base.as_mut_ptr(),
                    sc.tov_base.len(),
                    sc.toc_base.as_mut_ptr(),
                    sc.toc_base.len(),
                    max_iters,
                    plain.as_mut_ptr(),
                    plain.len(),
                )
            },
            (_, RattleMode::Rust) => unreachable!(),
        }
    }))
}
