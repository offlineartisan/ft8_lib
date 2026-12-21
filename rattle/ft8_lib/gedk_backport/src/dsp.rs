//! Pure-Rust port of `kgoba/ft8_lib` (commit `9fec6ca39886`) with verified Stage 6 backports:
//! - CRC-14 (`ftx_compute_crc`, `ftx_extract_crc`, `ftx_add_crc`): 256-entry byte-wise LUT
//! - LDPC(174,91) encoding + FT8/FT4 symbol & Costas framing: 64-bit word-parallel `count_ones()` parity
//! - LDPC(174,91) Belief Propagation (`bp_decode`): SoA 8-lane chunked branchless `fast_tanh`/`fast_atanh`,
//!   degree-6 check padding (`1.0f32`), exact left-to-right prefix-reused check products, unrolled 7-way XOR check
//! - Costas sync candidate search (`ftx_find_candidates`): hoisted tap tables, branchless 16-wide `[i16; 16]`
//!   4-neighbor accumulation, exact signed multiplicative reciprocal division (`shift = 21`)
//! - LLR extraction (`ftx_decode_candidate`): shared-pair integer `u8` max4/max2 with exact offset cancellation

use crate::constants::*;
use std::cell::RefCell;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Ft4 = 0,
    Ft8 = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Candidate {
    pub score: i16,
    pub time_offset: i16,
    pub freq_offset: i16,
    pub time_sub: u8,
    pub freq_sub: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DecodeStatus {
    pub ldpc_errors: i32,
    pub crc_extracted: u16,
    pub crc_calculated: u16,
}

pub struct Waterfall<'a> {
    pub num_blocks: i32,
    pub num_bins: i32,
    pub time_osr: i32,
    pub freq_osr: i32,
    pub block_stride: i32,
    pub protocol: Protocol,
    pub mag: &'a [u8],
}

// ---------------------------------------------------------------------------
// Precomputed Pure-Rust Tables & Thread-Local Scratch (100% Safe Rust)
// ---------------------------------------------------------------------------

struct RustOptTables {
    crc14_lut: [u16; 256],
    gen_lo: [u64; FTX_LDPC_M],
    gen_hi: [u32; FTX_LDPC_M],
    nm_pad: [u8; 581],
    edge_to_toc: [u16; 528],
    toc_to_tov: [u16; 616],
}

fn opt_tables() -> &'static RustOptTables {
    static TABLES: OnceLock<RustOptTables> = OnceLock::new();
    TABLES.get_or_init(|| {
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

        let mut gen_lo = [0u64; FTX_LDPC_M];
        let mut gen_hi = [0u32; FTX_LDPC_M];
        for i in 0..FTX_LDPC_M {
            let row = &FTX_LDPC_GENERATOR[i];
            gen_lo[i] = u64::from_le_bytes([
                row[0], row[1], row[2], row[3], row[4], row[5], row[6], row[7],
            ]);
            gen_hi[i] = u32::from_le_bytes([row[8], row[9], row[10], row[11]]);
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

        RustOptTables {
            crc14_lut,
            gen_lo,
            gen_hi,
            nm_pad,
            edge_to_toc,
            toc_to_tov,
        }
    })
}

struct RustBpScratch {
    cw_pad: [f32; 176],
    tov_soa: [f32; 529],
    toc_soa: [f32; 617],
    tmp_c: [f32; 529],
    tmp_v: [f32; 617],
    plain_pad: [u8; 176],
}

impl Default for RustBpScratch {
    fn default() -> Self {
        Self {
            cw_pad: [0.0; 176],
            tov_soa: [0.0; 529],
            toc_soa: [1.0; 617],
            tmp_c: [0.0; 529],
            tmp_v: [0.0; 617],
            plain_pad: [0; 176],
        }
    }
}

thread_local! {
    static RUST_SCRATCH: RefCell<RustBpScratch> = RefCell::new(RustBpScratch::default());
}

// ---------------------------------------------------------------------------
// CRC-14
// ---------------------------------------------------------------------------

pub fn ftx_compute_crc(message: &[u8], num_bits: usize) -> u16 {
    #[cfg(feature = "rattle")]
    if let Some(crc) = crate::rattle_bridge::try_compute_crc(message, num_bits) {
        return crc;
    }
    let lut = &opt_tables().crc14_lut;
    let full_bytes = num_bits / 8;
    let rem_bits = num_bits % 8;
    let mut rem: u16 = 0;
    for &b in &message[..full_bytes] {
        let idx = ((rem >> 6) as u8 ^ b) as usize;
        rem = ((rem << 8) ^ lut[idx]) & 0x3FFF;
    }
    if rem_bits > 0 {
        rem ^= (message[full_bytes] as u16) << 6;
        for _ in 0..rem_bits {
            if (rem & 0x2000) != 0 {
                rem = (rem << 1) ^ FT8_CRC_POLYNOMIAL;
            } else {
                rem <<= 1;
            }
        }
    }
    rem & 0x3FFF
}

pub fn ftx_extract_crc(a91: &[u8; FTX_LDPC_K_BYTES]) -> u16 {
    (((a91[9] & 0x07) as u16) << 11) | ((a91[10] as u16) << 3) | ((a91[11] >> 5) as u16)
}

pub fn ftx_add_crc(payload: &[u8; 10], a91: &mut [u8; FTX_LDPC_K_BYTES]) {
    a91[..10].copy_from_slice(payload);
    a91[9] &= 0xF8;
    a91[10] = 0;
    let checksum = ftx_compute_crc(a91, 96 - 14);
    a91[9] |= (checksum >> 11) as u8;
    a91[10] = (checksum >> 3) as u8;
    a91[11] = (checksum << 5) as u8;
}

// ---------------------------------------------------------------------------
// LDPC(174, 91) Encoder & FT8/FT4 Modulator Symbols
// ---------------------------------------------------------------------------

pub fn encode174(message: &[u8; FTX_LDPC_K_BYTES], codeword: &mut [u8; FTX_LDPC_N_BYTES]) {
    #[cfg(feature = "rattle")]
    if crate::rattle_bridge::try_encode174(message, codeword) {
        return;
    }
    codeword[..FTX_LDPC_K_BYTES].copy_from_slice(message);
    codeword[FTX_LDPC_K_BYTES..].fill(0);

    let tbl = opt_tables();
    let m_lo = u64::from_le_bytes([
        message[0], message[1], message[2], message[3], message[4], message[5], message[6],
        message[7],
    ]);
    let m_hi = u32::from_le_bytes([message[8], message[9], message[10], message[11]]);

    let mut col_mask: u8 = 0x80u8 >> (FTX_LDPC_K % 8);
    let mut col_idx: usize = FTX_LDPC_K_BYTES - 1;
    for i in 0..FTX_LDPC_M {
        let parity = ((m_lo & tbl.gen_lo[i]).count_ones() ^ (m_hi & tbl.gen_hi[i]).count_ones()) & 1;
        if parity != 0 {
            codeword[col_idx] |= col_mask;
        }
        col_mask >>= 1;
        if col_mask == 0 {
            col_mask = 0x80;
            col_idx += 1;
        }
    }
}

pub fn ft8_encode(payload: &[u8; 10], tones: &mut [u8; FT8_NN]) {
    #[cfg(feature = "rattle")]
    if crate::rattle_bridge::try_ft8_encode(payload, tones) {
        return;
    }
    let mut a91 = [0u8; FTX_LDPC_K_BYTES];
    ftx_add_crc(payload, &mut a91);
    let mut codeword = [0u8; FTX_LDPC_N_BYTES];
    encode174(&a91, &mut codeword);

    tones[0..7].copy_from_slice(&FT8_COSTAS_PATTERN);
    tones[36..43].copy_from_slice(&FT8_COSTAS_PATTERN);
    tones[72..79].copy_from_slice(&FT8_COSTAS_PATTERN);

    let mut bit_pos = 0usize;
    for i_tone in 7..36 {
        let b0 = (codeword[bit_pos >> 3] >> (7 - (bit_pos & 7))) & 1;
        let p1 = bit_pos + 1;
        let b1 = (codeword[p1 >> 3] >> (7 - (p1 & 7))) & 1;
        let p2 = bit_pos + 2;
        let b2 = (codeword[p2 >> 3] >> (7 - (p2 & 7))) & 1;
        tones[i_tone] = FT8_GRAY_MAP[((b0 << 2) | (b1 << 1) | b2) as usize];
        bit_pos += 3;
    }
    for i_tone in 43..72 {
        let b0 = (codeword[bit_pos >> 3] >> (7 - (bit_pos & 7))) & 1;
        let p1 = bit_pos + 1;
        let b1 = (codeword[p1 >> 3] >> (7 - (p1 & 7))) & 1;
        let p2 = bit_pos + 2;
        let b2 = (codeword[p2 >> 3] >> (7 - (p2 & 7))) & 1;
        tones[i_tone] = FT8_GRAY_MAP[((b0 << 2) | (b1 << 1) | b2) as usize];
        bit_pos += 3;
    }
}

pub fn ft4_encode(payload: &[u8; 10], tones: &mut [u8; FT4_NN]) {
    #[cfg(feature = "rattle")]
    if crate::rattle_bridge::try_ft4_encode(payload, tones) {
        return;
    }
    let mut payload_xor = [0u8; 10];
    for i in 0..10 {
        payload_xor[i] = payload[i] ^ FT4_XOR_SEQUENCE[i];
    }
    let mut a91 = [0u8; FTX_LDPC_K_BYTES];
    ftx_add_crc(&payload_xor, &mut a91);
    let mut codeword = [0u8; FTX_LDPC_N_BYTES];
    encode174(&a91, &mut codeword);

    tones[0] = 0;
    tones[1..5].copy_from_slice(&FT4_COSTAS_PATTERN[0]);
    tones[34..38].copy_from_slice(&FT4_COSTAS_PATTERN[1]);
    tones[67..71].copy_from_slice(&FT4_COSTAS_PATTERN[2]);
    tones[100..104].copy_from_slice(&FT4_COSTAS_PATTERN[3]);
    tones[104] = 0;

    let mut bit_pos = 0usize;
    for &(start, end) in &[(5usize, 34usize), (38, 67), (71, 100)] {
        for i_tone in start..end {
            let b0 = (codeword[bit_pos >> 3] >> (7 - (bit_pos & 7))) & 1;
            let p1 = bit_pos + 1;
            let b1 = (codeword[p1 >> 3] >> (7 - (p1 & 7))) & 1;
            tones[i_tone] = FT4_GRAY_MAP[((b0 << 1) | b1) as usize];
            bit_pos += 2;
        }
    }
}

// ---------------------------------------------------------------------------
// LDPC(174, 91) Decoders (Belief Propagation & Sum-Product)
// ---------------------------------------------------------------------------

#[inline(always)]
fn fast_tanh_branchless(x: f32) -> f32 {
    let x2 = x * x;
    let a = x * (945.0f32 + x2 * (105.0f32 + x2));
    let b = 945.0f32 + x2 * (420.0f32 + x2 * 15.0f32);
    let r = a / b;
    let hi = if x > 4.97f32 { 1.0f32 } else { r };
    if x < -4.97f32 { -1.0f32 } else { hi }
}

#[inline(always)]
fn fast_atanh(x: f32) -> f32 {
    let x2 = x * x;
    let a = x * (945.0f32 + x2 * (-735.0f32 + x2 * 64.0f32));
    let b = 945.0f32 + x2 * (-1050.0f32 + x2 * 225.0f32);
    a / b
}

pub fn ldpc_check(codeword: &[u8; FTX_LDPC_N]) -> i32 {
    let mut errors = 0i32;
    for m in 0..FTX_LDPC_M {
        let mut x = 0u8;
        let nr = FTX_LDPC_NUM_ROWS[m] as usize;
        for i in 0..nr {
            x ^= codeword[(FTX_LDPC_NM[m][i] as usize) - 1];
        }
        if x != 0 {
            errors += 1;
        }
    }
    errors
}

#[inline(always)]
fn ldpc_check_padded(plain_pad: &[u8; 176], nm_pad: &[u8; 581]) -> i32 {
    let mut errors = 0i32;
    for m in 0..FTX_LDPC_M {
        let b = m * 7;
        let x = plain_pad[nm_pad[b] as usize]
            ^ plain_pad[nm_pad[b + 1] as usize]
            ^ plain_pad[nm_pad[b + 2] as usize]
            ^ plain_pad[nm_pad[b + 3] as usize]
            ^ plain_pad[nm_pad[b + 4] as usize]
            ^ plain_pad[nm_pad[b + 5] as usize]
            ^ plain_pad[nm_pad[b + 6] as usize];
        errors += (x != 0) as i32;
    }
    errors
}

pub fn ldpc_decode(codeword: &[f32; FTX_LDPC_N], max_iters: i32, plain: &mut [u8; FTX_LDPC_N]) -> i32 {
    #[cfg(feature = "rattle")]
    if let Some(err) = crate::rattle_bridge::try_ldpc_decode(codeword, max_iters, plain) {
        return err;
    }
    let mut m_arr = [[0.0f32; FTX_LDPC_N]; FTX_LDPC_M];
    let mut e_arr = [[0.0f32; FTX_LDPC_N]; FTX_LDPC_M];
    let mut min_errors = FTX_LDPC_M as i32;

    for j in 0..FTX_LDPC_M {
        m_arr[j].copy_from_slice(codeword);
    }

    for _iter in 0..max_iters {
        for j in 0..FTX_LDPC_M {
            let nr = FTX_LDPC_NUM_ROWS[j] as usize;
            for ii1 in 0..nr {
                let i1 = (FTX_LDPC_NM[j][ii1] as usize) - 1;
                let mut a = 1.0f32;
                for ii2 in 0..nr {
                    let i2 = (FTX_LDPC_NM[j][ii2] as usize) - 1;
                    if i2 != i1 {
                        a *= fast_tanh_branchless(-m_arr[j][i2] * 0.5f32);
                    }
                }
                e_arr[j][i1] = -2.0f32 * fast_atanh(a);
            }
        }

        for i in 0..FTX_LDPC_N {
            let mut l = codeword[i];
            for j in 0..3 {
                l += e_arr[(FTX_LDPC_MN[i][j] as usize) - 1][i];
            }
            plain[i] = if l > 0.0f32 { 1 } else { 0 };
        }

        let errors = ldpc_check(plain);
        if errors < min_errors {
            min_errors = errors;
            if errors == 0 {
                break;
            }
        }

        for i in 0..FTX_LDPC_N {
            for ji1 in 0..3 {
                let j1 = (FTX_LDPC_MN[i][ji1] as usize) - 1;
                let mut l = codeword[i];
                for ji2 in 0..3 {
                    if ji1 != ji2 {
                        let j2 = (FTX_LDPC_MN[i][ji2] as usize) - 1;
                        l += e_arr[j2][i];
                    }
                }
                m_arr[j1][i] = l;
            }
        }
    }

    min_errors
}

#[inline(never)]
fn bp_step_c_rust(cw_pad: &[f32; 176], tov_soa: &[f32; 529], tmp_c: &mut [f32; 529]) {
    let t0 = &tov_soa[0..176];
    let t1 = &tov_soa[176..352];
    let t2 = &tov_soa[352..528];
    let (o0, rest) = tmp_c.split_at_mut(176);
    let (o1, rest2) = rest.split_at_mut(176);
    let o2 = &mut rest2[..176];
    for i in 0..176 {
        o0[i] = fast_tanh_branchless(((cw_pad[i] + t1[i]) + t2[i]) * -0.5f32);
    }
    for i in 0..176 {
        o1[i] = fast_tanh_branchless(((cw_pad[i] + t0[i]) + t2[i]) * -0.5f32);
    }
    for i in 0..176 {
        o2[i] = fast_tanh_branchless(((cw_pad[i] + t0[i]) + t1[i]) * -0.5f32);
    }
    tmp_c[528] = 1.0f32;
}

#[inline(never)]
fn bp_step_d_rust(toc_soa: &[f32; 617], tmp_v: &mut [f32; 617]) {
    for cg in 0..11 {
        let base = cg * 56;
        let c0 = &toc_soa[base..base + 8];
        let c1 = &toc_soa[base + 8..base + 16];
        let c2 = &toc_soa[base + 16..base + 24];
        let c3 = &toc_soa[base + 24..base + 32];
        let c4 = &toc_soa[base + 32..base + 40];
        let c5 = &toc_soa[base + 40..base + 48];
        let c6 = &toc_soa[base + 48..base + 56];

        let mut tmn0 = [0.0f32; 8];
        let mut tmn1 = [0.0f32; 8];
        let mut tmn2 = [0.0f32; 8];
        let mut tmn3 = [0.0f32; 8];
        let mut tmn4 = [0.0f32; 8];
        let mut tmn5 = [0.0f32; 8];
        let mut tmn6 = [0.0f32; 8];

        for l in 0..8 {
            let x0 = c0[l];
            let x1 = c1[l];
            let x2 = c2[l];
            let x3 = c3[l];
            let x4 = c4[l];
            let x5 = c5[l];
            let x6 = c6[l];
            let p2 = x0 * x1;
            let p3 = p2 * x2;
            let p4 = p3 * x3;
            let p5 = p4 * x4;
            tmn6[l] = p5 * x5;
            tmn5[l] = p5 * x6;
            tmn4[l] = (p4 * x5) * x6;
            tmn3[l] = ((p3 * x4) * x5) * x6;
            tmn2[l] = (((p2 * x3) * x4) * x5) * x6;
            tmn1[l] = ((((x0 * x2) * x3) * x4) * x5) * x6;
            tmn0[l] = ((((x1 * x2) * x3) * x4) * x5) * x6;
        }

        let dst = &mut tmp_v[base..base + 56];
        for l in 0..8 {
            dst[l] = -2.0f32 * fast_atanh(tmn0[l]);
        }
        for l in 0..8 {
            dst[8 + l] = -2.0f32 * fast_atanh(tmn1[l]);
        }
        for l in 0..8 {
            dst[16 + l] = -2.0f32 * fast_atanh(tmn2[l]);
        }
        for l in 0..8 {
            dst[24 + l] = -2.0f32 * fast_atanh(tmn3[l]);
        }
        for l in 0..8 {
            dst[32 + l] = -2.0f32 * fast_atanh(tmn4[l]);
        }
        for l in 0..8 {
            dst[40 + l] = -2.0f32 * fast_atanh(tmn5[l]);
        }
        for l in 0..8 {
            dst[48 + l] = -2.0f32 * fast_atanh(tmn6[l]);
        }
    }
    tmp_v[616] = 0.0f32;
}

pub fn bp_decode(codeword: &[f32; FTX_LDPC_N], max_iters: i32, plain: &mut [u8; FTX_LDPC_N]) -> i32 {
    #[cfg(feature = "rattle")]
    if let Some(err) = crate::rattle_bridge::try_bp_decode(codeword, max_iters, plain) {
        return err;
    }
    let tbl = opt_tables();
    RUST_SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        sc.cw_pad[..FTX_LDPC_N].copy_from_slice(codeword);
        sc.cw_pad[174] = 0.0f32;
        sc.cw_pad[175] = 0.0f32;
        sc.tov_soa.fill(0.0f32);

        let mut min_errors = FTX_LDPC_M as i32;
        for _iter in 0..max_iters {
            let mut plain_sum = 0i32;
            for n in 0..FTX_LDPC_N {
                let v = ((sc.cw_pad[n] + sc.tov_soa[n]) + sc.tov_soa[176 + n]) + sc.tov_soa[352 + n];
                let bit = (v > 0.0f32) as u8;
                sc.plain_pad[n] = bit;
                plain_sum += bit as i32;
            }
            sc.plain_pad[174] = 0;
            sc.plain_pad[175] = 0;
            if plain_sum == 0 {
                break;
            }

            let errors = ldpc_check_padded(&sc.plain_pad, &tbl.nm_pad);
            if errors < min_errors {
                min_errors = errors;
                if errors == 0 {
                    break;
                }
            }

            let RustBpScratch {
                cw_pad,
                tov_soa,
                toc_soa,
                tmp_c,
                tmp_v,
                ..
            } = &mut *sc;

            bp_step_c_rust(cw_pad, tov_soa, tmp_c);
            for (dst, &idx) in toc_soa[..616].iter_mut().zip(tbl.toc_to_tov.iter()) {
                *dst = tmp_c[(idx as usize).min(528)];
            }

            bp_step_d_rust(toc_soa, tmp_v);
            for (dst, &idx) in tov_soa[..528].iter_mut().zip(tbl.edge_to_toc.iter()) {
                *dst = tmp_v[(idx as usize).min(616)];
            }
        }

        plain.copy_from_slice(&sc.plain_pad[..FTX_LDPC_N]);
        min_errors
    })
}

// ---------------------------------------------------------------------------
// Costas Sync Search & Candidate Decoding
// ---------------------------------------------------------------------------

#[inline]
fn get_cand_mag_offset(wf: &Waterfall<'_>, c: &Candidate) -> i32 {
    let mut offset = c.time_offset as i32;
    offset = offset * wf.time_osr + c.time_sub as i32;
    offset = offset * wf.freq_osr + c.freq_sub as i32;
    offset = offset * wf.num_bins + c.freq_offset as i32;
    offset
}

#[inline(always)]
fn div_mul21_i32(s: i32, mul_rec: i32) -> i16 {
    if s < 0 {
        let q = (s.wrapping_neg().wrapping_mul(mul_rec)) >> 21;
        q.wrapping_neg() as i16
    } else {
        ((s.wrapping_mul(mul_rec)) >> 21) as i16
    }
}

fn ft8_sync_scores_row_rust(
    wf: &Waterfall<'_>,
    time_sub: usize,
    freq_sub: usize,
    time_offset: i32,
    scores: &mut [i16],
) -> usize {
    let num_blocks = wf.num_blocks as usize;
    let num_bins = wf.num_bins as usize;
    let num_f = num_bins - 7;
    let block_stride = wf.block_stride as usize;
    let sub_off = (time_sub * (wf.freq_osr as usize) + freq_sub) * num_bins;
    let mag = wf.mag;

    let mut tap_c = [0usize; 21];
    let mut tap_l = [0usize; 21];
    let mut tap_r = [0usize; 21];
    let mut tap_p = [0usize; 21];
    let mut tap_n = [0usize; 21];
    let mut nt = 0usize;
    let mut num_average = 0i32;

    for m in 0..FT8_NUM_SYNC {
        for k in 0..FT8_LENGTH_SYNC {
            let block_abs = time_offset + (FT8_SYNC_OFFSET * m + k) as i32;
            if block_abs < 0 {
                continue;
            }
            let b_u = block_abs as usize;
            if b_u >= num_blocks {
                break;
            }
            let row_off = b_u * block_stride + sub_off;
            let sm = FT8_COSTAS_PATTERN[k] as usize;
            let base = row_off + sm;
            let has_l = sm > 0;
            let has_r = sm < 7;
            let has_p = k > 0 && b_u > 0;
            let has_n = (k + 1) < FT8_LENGTH_SYNC && (b_u + 1) < num_blocks;

            tap_c[nt] = base;
            tap_l[nt] = if has_l { base - 1 } else { base };
            tap_r[nt] = if has_r { base + 1 } else { base };
            tap_p[nt] = if has_p { base - block_stride } else { base };
            tap_n[nt] = if has_n { base + block_stride } else { base };
            num_average += (has_l as i32) + (has_r as i32) + (has_p as i32) + (has_n as i32);
            nt += 1;
        }
    }

    if num_average <= 0 {
        scores[..num_f].fill(0);
        return num_f;
    }

    let mul_rec = (2097152 + num_average - 1) / num_average;
    let mut f = 0usize;
    while f + 16 <= num_f {
        let mut acc = [0i16; 16];
        for t in 0..nt {
            let sc = &mag[tap_c[t] + f..tap_c[t] + f + 16];
            let sl = &mag[tap_l[t] + f..tap_l[t] + f + 16];
            let sr = &mag[tap_r[t] + f..tap_r[t] + f + 16];
            let sp = &mag[tap_p[t] + f..tap_p[t] + f + 16];
            let sn = &mag[tap_n[t] + f..tap_n[t] + f + 16];
            for l in 0..16 {
                let c = sc[l] as i16;
                let d = ((c << 2) - (sl[l] as i16) - (sr[l] as i16)) - ((sp[l] as i16) + (sn[l] as i16));
                acc[l] = acc[l].wrapping_add(d);
            }
        }
        let dst = &mut scores[f..f + 16];
        for l in 0..16 {
            dst[l] = div_mul21_i32(acc[l] as i32, mul_rec);
        }
        f += 16;
    }
    while f < num_f {
        let mut s = 0i32;
        for t in 0..nt {
            let c = mag[tap_c[t] + f] as i32;
            let l = mag[tap_l[t] + f] as i32;
            let r = mag[tap_r[t] + f] as i32;
            let p = mag[tap_p[t] + f] as i32;
            let n = mag[tap_n[t] + f] as i32;
            s += (c << 2) - l - r - p - n;
        }
        scores[f] = div_mul21_i32(s, mul_rec);
        f += 1;
    }
    num_f
}

fn ft4_sync_scores_row_rust(
    wf: &Waterfall<'_>,
    time_sub: usize,
    freq_sub: usize,
    time_offset: i32,
    scores: &mut [i16],
) -> usize {
    let num_blocks = wf.num_blocks as usize;
    let num_bins = wf.num_bins as usize;
    let num_f = num_bins - 3;
    let block_stride = wf.block_stride as usize;
    let sub_off = (time_sub * (wf.freq_osr as usize) + freq_sub) * num_bins;
    let mag = wf.mag;

    let mut tap_c = [0usize; 16];
    let mut tap_l = [0usize; 16];
    let mut tap_r = [0usize; 16];
    let mut tap_p = [0usize; 16];
    let mut tap_n = [0usize; 16];
    let mut nt = 0usize;
    let mut num_average = 0i32;

    for m in 0..FT4_NUM_SYNC {
        for k in 0..FT4_LENGTH_SYNC {
            let block_abs = time_offset + (1 + FT4_SYNC_OFFSET * m + k) as i32;
            if block_abs < 0 {
                continue;
            }
            let b_u = block_abs as usize;
            if b_u >= num_blocks {
                break;
            }
            let row_off = b_u * block_stride + sub_off;
            let sm = FT4_COSTAS_PATTERN[m][k] as usize;
            let base = row_off + sm;
            let has_l = sm > 0;
            let has_r = sm < 3;
            let has_p = k > 0 && b_u > 0;
            let has_n = (k + 1) < FT4_LENGTH_SYNC && (b_u + 1) < num_blocks;

            tap_c[nt] = base;
            tap_l[nt] = if has_l { base - 1 } else { base };
            tap_r[nt] = if has_r { base + 1 } else { base };
            tap_p[nt] = if has_p { base - block_stride } else { base };
            tap_n[nt] = if has_n { base + block_stride } else { base };
            num_average += (has_l as i32) + (has_r as i32) + (has_p as i32) + (has_n as i32);
            nt += 1;
        }
    }

    if num_average <= 0 {
        scores[..num_f].fill(0);
        return num_f;
    }

    let mul_rec = (2097152 + num_average - 1) / num_average;
    let mut f = 0usize;
    while f + 16 <= num_f {
        let mut acc = [0i16; 16];
        for t in 0..nt {
            let sc = &mag[tap_c[t] + f..tap_c[t] + f + 16];
            let sl = &mag[tap_l[t] + f..tap_l[t] + f + 16];
            let sr = &mag[tap_r[t] + f..tap_r[t] + f + 16];
            let sp = &mag[tap_p[t] + f..tap_p[t] + f + 16];
            let sn = &mag[tap_n[t] + f..tap_n[t] + f + 16];
            for l in 0..16 {
                let c = sc[l] as i16;
                let d = ((c << 2) - (sl[l] as i16) - (sr[l] as i16)) - ((sp[l] as i16) + (sn[l] as i16));
                acc[l] = acc[l].wrapping_add(d);
            }
        }
        let dst = &mut scores[f..f + 16];
        for l in 0..16 {
            dst[l] = div_mul21_i32(acc[l] as i32, mul_rec);
        }
        f += 16;
    }
    while f < num_f {
        let mut s = 0i32;
        for t in 0..nt {
            let c = mag[tap_c[t] + f] as i32;
            let l = mag[tap_l[t] + f] as i32;
            let r = mag[tap_r[t] + f] as i32;
            let p = mag[tap_p[t] + f] as i32;
            let n = mag[tap_n[t] + f] as i32;
            s += (c << 2) - l - r - p - n;
        }
        scores[f] = div_mul21_i32(s, mul_rec);
        f += 1;
    }
    num_f
}

fn heapify_down(heap: &mut [Candidate], heap_size: usize) {
    let mut current = 0usize;
    loop {
        let left = 2 * current + 1;
        let right = left + 1;
        let mut smallest = current;
        if left < heap_size && heap[left].score < heap[smallest].score {
            smallest = left;
        }
        if right < heap_size && heap[right].score < heap[smallest].score {
            smallest = right;
        }
        if smallest == current {
            break;
        }
        heap.swap(smallest, current);
        current = smallest;
    }
}

fn heapify_up(heap: &mut [Candidate], heap_size: usize) {
    let mut current = heap_size - 1;
    while current > 0 {
        let parent = (current - 1) / 2;
        if !(heap[current].score < heap[parent].score) {
            break;
        }
        heap.swap(parent, current);
        current = parent;
    }
}

pub fn ftx_find_candidates(wf: &Waterfall<'_>, heap: &mut [Candidate], min_score: i32) -> usize {
    let num_candidates = heap.len();
    let mut heap_size = 0usize;
    let mut cand = Candidate::default();
    let mut row_scores = vec![0i16; wf.num_bins.max(0) as usize];

    for time_sub in 0..wf.time_osr {
        cand.time_sub = time_sub as u8;
        for freq_sub in 0..wf.freq_osr {
            cand.freq_sub = freq_sub as u8;
            for time_offset in -10..20 {
                cand.time_offset = time_offset as i16;
                #[cfg(feature = "rattle")]
                let rattle_n = crate::rattle_bridge::try_sync_scores_row(
                    wf,
                    time_sub as usize,
                    freq_sub as usize,
                    time_offset,
                    &mut row_scores,
                );
                #[cfg(not(feature = "rattle"))]
                let rattle_n: Option<usize> = None;

                let num_f = match rattle_n {
                    Some(n) => n,
                    None => match wf.protocol {
                        Protocol::Ft4 => ft4_sync_scores_row_rust(
                            wf,
                            time_sub as usize,
                            freq_sub as usize,
                            time_offset,
                            &mut row_scores,
                        ),
                        Protocol::Ft8 => ft8_sync_scores_row_rust(
                            wf,
                            time_sub as usize,
                            freq_sub as usize,
                            time_offset,
                            &mut row_scores,
                        ),
                    },
                };

                let mut thresh = if heap_size == num_candidates && num_candidates > 0 {
                    min_score.max((heap[0].score as i32) + 1)
                } else {
                    min_score
                };

                for (freq_offset, &sc_i16) in row_scores[..num_f].iter().enumerate() {
                    let sc = sc_i16 as i32;
                    if sc >= thresh {
                        cand.freq_offset = freq_offset as i16;
                        cand.score = sc_i16;
                        if heap_size == num_candidates && cand.score > heap[0].score {
                            heap_size -= 1;
                            heap[0] = heap[heap_size];
                            heapify_down(heap, heap_size);
                        }
                        if heap_size < num_candidates {
                            heap[heap_size] = cand;
                            heap_size += 1;
                            heapify_up(heap, heap_size);
                            if heap_size == num_candidates {
                                thresh = min_score.max((heap[0].score as i32) + 1);
                            }
                        }
                    }
                }
            }
        }
    }

    let mut len_unsorted = heap_size;
    while len_unsorted > 1 {
        heap.swap(len_unsorted - 1, 0);
        len_unsorted -= 1;
        heapify_down(heap, len_unsorted);
    }

    heap_size
}

#[inline(always)]
fn max2_u8(a: u8, b: u8) -> u8 {
    if a >= b { a } else { b }
}

fn ft4_extract_likelihood(wf: &Waterfall<'_>, cand: &Candidate, log174: &mut [f32; FTX_LDPC_N]) {
    let mag_base = get_cand_mag_offset(wf, cand);
    for k in 0..FT4_ND as i32 {
        let sym_idx = k + if k < 29 { 5 } else if k < 58 { 9 } else { 13 };
        let bit_idx = (2 * k) as usize;
        let block = cand.time_offset as i32 + sym_idx;
        if block < 0 || block >= wf.num_blocks {
            log174[bit_idx] = 0.0;
            log174[bit_idx + 1] = 0.0;
        } else {
            let off = (mag_base + sym_idx * wf.block_stride) as usize;
            let s0 = wf.mag[off];
            let s1 = wf.mag[off + 1];
            let s2 = wf.mag[off + 3];
            let s3 = wf.mag[off + 2];
            log174[bit_idx] = ((max2_u8(s2, s3) as i32) - (max2_u8(s0, s1) as i32)) as f32 * 0.5f32;
            log174[bit_idx + 1] = ((max2_u8(s1, s3) as i32) - (max2_u8(s0, s2) as i32)) as f32 * 0.5f32;
        }
    }
}

fn ft8_extract_likelihood(wf: &Waterfall<'_>, cand: &Candidate, log174: &mut [f32; FTX_LDPC_N]) {
    let mag_base = get_cand_mag_offset(wf, cand);
    for k in 0..FT8_ND as i32 {
        let sym_idx = k + if k < 29 { 7 } else { 14 };
        let bit_idx = (3 * k) as usize;
        let block = cand.time_offset as i32 + sym_idx;
        if block < 0 || block >= wf.num_blocks {
            log174[bit_idx] = 0.0;
            log174[bit_idx + 1] = 0.0;
            log174[bit_idx + 2] = 0.0;
        } else {
            let off = (mag_base + sym_idx * wf.block_stride) as usize;
            let s0 = wf.mag[off];
            let s1 = wf.mag[off + 1];
            let s2 = wf.mag[off + 3];
            let s3 = wf.mag[off + 2];
            let s4 = wf.mag[off + 5];
            let s5 = wf.mag[off + 6];
            let s6 = wf.mag[off + 4];
            let s7 = wf.mag[off + 7];
            let m01 = max2_u8(s0, s1);
            let m23 = max2_u8(s2, s3);
            let m45 = max2_u8(s4, s5);
            let m67 = max2_u8(s6, s7);
            log174[bit_idx] = ((max2_u8(m45, m67) as i32) - (max2_u8(m01, m23) as i32)) as f32 * 0.5f32;
            log174[bit_idx + 1] = ((max2_u8(m23, m67) as i32) - (max2_u8(m01, m45) as i32)) as f32 * 0.5f32;
            log174[bit_idx + 2] = ((max2_u8(max2_u8(s1, s3), max2_u8(s5, s7)) as i32)
                - (max2_u8(max2_u8(s0, s2), max2_u8(s4, s6)) as i32)) as f32
                * 0.5f32;
        }
    }
}

fn ftx_normalize_logl(log174: &mut [f32; FTX_LDPC_N]) {
    let mut sum = 0.0f32;
    let mut sum2 = 0.0f32;
    for &v in log174.iter() {
        sum += v;
        sum2 += v * v;
    }
    let inv_n = 1.0f32 / (FTX_LDPC_N as f32);
    let variance = (sum2 - (sum * sum * inv_n)) * inv_n;
    let norm_factor = (24.0f32 / variance).sqrt();
    for v in log174.iter_mut() {
        *v *= norm_factor;
    }
}

fn pack_bits(bit_array: &[u8], num_bits: usize, packed: &mut [u8]) {
    let num_bytes = (num_bits + 7) / 8;
    packed[..num_bytes].fill(0);
    let mut mask: u8 = 0x80;
    let mut byte_idx = 0usize;
    for i in 0..num_bits {
        if bit_array[i] != 0 {
            packed[byte_idx] |= mask;
        }
        mask >>= 1;
        if mask == 0 {
            mask = 0x80;
            byte_idx += 1;
        }
    }
}

pub fn ftx_decode_candidate(
    wf: &Waterfall<'_>,
    cand: &Candidate,
    max_iterations: i32,
    payload_out: &mut [u8; 10],
) -> (bool, DecodeStatus) {
    let mut plain174 = [0u8; FTX_LDPC_N];
    let mut status = DecodeStatus::default();

    #[cfg(feature = "rattle")]
    let rattle_err =
        crate::rattle_bridge::try_decode_candidate_ldpc(wf, cand, max_iterations, &mut plain174);
    #[cfg(not(feature = "rattle"))]
    let rattle_err: Option<i32> = None;

    if let Some(err) = rattle_err {
        status.ldpc_errors = err;
    } else {
        let mut log174 = [0.0f32; FTX_LDPC_N];
        match wf.protocol {
            Protocol::Ft4 => ft4_extract_likelihood(wf, cand, &mut log174),
            Protocol::Ft8 => ft8_extract_likelihood(wf, cand, &mut log174),
        }
        ftx_normalize_logl(&mut log174);
        status.ldpc_errors = bp_decode(&log174, max_iterations, &mut plain174);
    }
    if status.ldpc_errors > 0 {
        return (false, status);
    }

    let mut a91 = [0u8; FTX_LDPC_K_BYTES];
    pack_bits(&plain174, FTX_LDPC_K, &mut a91);
    status.crc_extracted = ftx_extract_crc(&a91);
    a91[9] &= 0xF8;
    a91[10] = 0;
    status.crc_calculated = ftx_compute_crc(&a91, 96 - 14);
    if status.crc_extracted != status.crc_calculated {
        return (false, status);
    }

    if wf.protocol == Protocol::Ft4 {
        for i in 0..10 {
            payload_out[i] = a91[i] ^ FT4_XOR_SEQUENCE[i];
        }
    } else {
        payload_out.copy_from_slice(&a91[..10]);
    }
    (true, status)
}
