#define _POSIX_C_SOURCE 200809L
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <pthread.h>

#include "ft8/constants.h"
#include "ft8/crc.h"
#include "ft8/decode.h"
#include "ft8/ldpc.h"

/* Stock fallback symbols compiled from unmodified upstream C via -D renaming. */
extern int stock_ftx_find_candidates(const ftx_waterfall_t* wf, int num_candidates, ftx_candidate_t heap[], int min_score);
extern bool stock_ftx_decode_candidate(const ftx_waterfall_t* wf, const ftx_candidate_t* cand, int max_iterations, ftx_message_t* message, ftx_decode_status_t* status);
extern void stock_bp_decode(float codeword[], int max_iters, uint8_t plain[], int* ok);
extern uint16_t stock_ftx_compute_crc(const uint8_t message[], int num_bits);

/* Proved 0-axiom Rattle AVX2 C ABI symbols from libft8_lib_rattle.so. */
extern uint16_t ft8_lib_rattle_compute_crc_opt(
    const uint8_t* message_ptr, size_t message_len,
    const uint16_t* crc14_lut_ptr, size_t crc14_lut_len,
    size_t num_bits);

extern size_t ft8_lib_rattle_ft8_sync_scores_row_opt(
    const uint8_t* mag_ptr, size_t mag_len,
    size_t num_blocks, size_t num_bins,
    size_t time_osr, size_t freq_osr,
    size_t time_sub, size_t freq_sub,
    int32_t time_offset,
    int16_t* scores_ptr, size_t scores_len);

extern size_t ft8_lib_rattle_ft4_sync_scores_row_opt(
    const uint8_t* mag_ptr, size_t mag_len,
    size_t num_blocks, size_t num_bins,
    size_t time_osr, size_t freq_osr,
    size_t time_sub, size_t freq_sub,
    int32_t time_offset,
    int16_t* scores_ptr, size_t scores_len);

extern int32_t ft8_lib_rattle_bp_decode_opt(
    const float* codeword_ptr, size_t codeword_len,
    const uint8_t* nm_pad_ptr, size_t nm_pad_len,
    const uint16_t* edge_to_toc_ptr, size_t edge_to_toc_len,
    const uint16_t* toc_to_tov_ptr, size_t toc_to_tov_len,
    float* cw_pad_ptr, size_t cw_pad_len,
    float* tov_soa_ptr, size_t tov_soa_len,
    float* toc_soa_ptr, size_t toc_soa_len,
    float* tmp_c_ptr, size_t tmp_c_len,
    float* tmp_v_ptr, size_t tmp_v_len,
    uint8_t* plain_pad_ptr, size_t plain_pad_len,
    int32_t max_iters);

extern void ft8_lib_rattle_ft4_extract_norm_opt(
    const uint8_t* mag_ptr, size_t mag_len,
    size_t num_blocks, size_t num_bins,
    size_t time_osr, size_t freq_osr,
    size_t time_sub, size_t freq_sub,
    int32_t time_offset, size_t freq_offset,
    float* log174_ptr, size_t log174_len);

extern int32_t ft8_lib_rattle_ft8_decode_candidate_opt(
    const uint8_t* mag_ptr, size_t mag_len,
    size_t num_blocks, size_t num_bins,
    size_t time_osr, size_t freq_osr,
    size_t time_sub, size_t freq_sub,
    int32_t time_offset, size_t freq_offset,
    const uint8_t* nm_pad_ptr, size_t nm_pad_len,
    const uint16_t* edge_to_toc_ptr, size_t edge_to_toc_len,
    const uint16_t* toc_to_tov_ptr, size_t toc_to_tov_len,
    float* log174_ptr, size_t log174_len,
    float* cw_pad_ptr, size_t cw_pad_len,
    float* tov_soa_ptr, size_t tov_soa_len,
    float* toc_soa_ptr, size_t toc_soa_len,
    float* tmp_c_ptr, size_t tmp_c_len,
    float* tmp_v_ptr, size_t tmp_v_len,
    uint8_t* plain_pad_ptr, size_t plain_pad_len,
    int32_t max_iters);

const char* ft8_demo_variant(void)
{
    return "rattle-opt";
}

static int g_has_avx2 = 0;
static uint16_t g_crc14_lut[256];
static uint8_t g_nm_pad[581];
static uint16_t g_edge_to_toc[528];
static uint16_t g_toc_to_tov[616];
static pthread_once_t g_init_once = PTHREAD_ONCE_INIT;

static void init_tables(void)
{
#if defined(__x86_64__) || defined(__i386__)
    g_has_avx2 = __builtin_cpu_supports("avx2") ? 1 : 0;
#else
    g_has_avx2 = 0;
#endif

    for (uint16_t byte = 0; byte < 256; ++byte)
    {
        uint16_t rem = (uint16_t)(byte << 6);
        for (int b = 0; b < 8; ++b)
        {
            if (rem & 0x2000u)
                rem = (uint16_t)((rem << 1) ^ FT8_CRC_POLYNOMIAL);
            else
                rem = (uint16_t)(rem << 1);
        }
        g_crc14_lut[byte] = (uint16_t)(rem & 0x3FFFu);
    }

    for (int i = 0; i < 581; ++i) g_nm_pad[i] = 174u;
    for (int i = 0; i < 528; ++i) g_edge_to_toc[i] = 616u;
    for (int i = 0; i < 616; ++i) g_toc_to_tov[i] = 528u;

    for (int m = 0; m < FTX_LDPC_M; ++m)
    {
        int nr = (int)kFTX_LDPC_Num_rows[m];
        for (int n_idx = 0; n_idx < nr; ++n_idx)
        {
            int n = (int)kFTX_LDPC_Nm[m][n_idx] - 1;
            g_nm_pad[m * 7 + n_idx] = (uint8_t)n;
            int m_idx = 0;
            for (int k = 0; k < 3; ++k)
            {
                if ((int)kFTX_LDPC_Mn[n][k] - 1 == m)
                {
                    m_idx = k;
                    break;
                }
            }
            int toc_idx = (m / 8) * 56 + n_idx * 8 + (m % 8);
            int tov_idx = m_idx * 176 + n;
            g_edge_to_toc[tov_idx] = (uint16_t)toc_idx;
            g_toc_to_tov[toc_idx] = (uint16_t)tov_idx;
        }
    }
}

typedef struct {
    float log174[174];
    float cw_pad[176];
    float tov_soa[529];
    float toc_soa[617];
    float tmp_c[529];
    float tmp_v[617];
    uint8_t plain_pad[176];
    int16_t scores[4096];
} rattle_scratch_t;

static _Thread_local rattle_scratch_t tls_sc;

static inline bool wf_fits_rattle(const ftx_waterfall_t* wf)
{
    if (!wf || !wf->mag) return false;
    int min_bins = (wf->protocol == FTX_PROTOCOL_FT4) ? 4 : 8;
    return wf->num_blocks > 0 && wf->num_blocks < 4096 &&
           wf->num_bins >= min_bins && wf->num_bins < 4096 &&
           wf->time_osr > 0 && wf->time_osr <= 16 &&
           wf->freq_osr > 0 && wf->freq_osr <= 16 &&
           wf->block_stride == wf->time_osr * wf->freq_osr * wf->num_bins;
}

static inline void heapify_down(ftx_candidate_t heap[], int heap_size)
{
    int current = 0;
    while (true)
    {
        int left = 2 * current + 1;
        int right = left + 1;
        int smallest = current;
        if (left < heap_size && heap[left].score < heap[smallest].score)
            smallest = left;
        if (right < heap_size && heap[right].score < heap[smallest].score)
            smallest = right;
        if (smallest == current)
            break;
        ftx_candidate_t tmp = heap[smallest];
        heap[smallest] = heap[current];
        heap[current] = tmp;
        current = smallest;
    }
}

static inline void heapify_up(ftx_candidate_t heap[], int heap_size)
{
    int current = heap_size - 1;
    while (current > 0)
    {
        int parent = (current - 1) / 2;
        if (!(heap[current].score < heap[parent].score))
            break;
        ftx_candidate_t tmp = heap[parent];
        heap[parent] = heap[current];
        heap[current] = tmp;
        current = parent;
    }
}

static inline void pack_bits_91(const uint8_t bit_array[], uint8_t packed[FTX_LDPC_K_BYTES])
{
    memset(packed, 0, FTX_LDPC_K_BYTES);
    uint8_t mask = 0x80;
    int byte_idx = 0;
    for (int i = 0; i < FTX_LDPC_K; ++i)
    {
        if (bit_array[i])
            packed[byte_idx] |= mask;
        mask >>= 1;
        if (!mask)
        {
            mask = 0x80;
            ++byte_idx;
        }
    }
}

uint16_t ftx_compute_crc(const uint8_t message[], int num_bits)
{
    pthread_once(&g_init_once, init_tables);
    if (!g_has_avx2 || !message || num_bits < 0 || num_bits > 1024)
        return stock_ftx_compute_crc(message, num_bits);
    size_t nbytes = (size_t)((num_bits + 7) / 8);
    return ft8_lib_rattle_compute_crc_opt(message, nbytes, g_crc14_lut, 256, (size_t)num_bits);
}

void bp_decode(float codeword[], int max_iters, uint8_t plain[], int* ok)
{
    pthread_once(&g_init_once, init_tables);
    if (!g_has_avx2 || !codeword || !plain || !ok || max_iters < 0 || max_iters > 1000)
    {
        stock_bp_decode(codeword, max_iters, plain, ok);
        return;
    }
    int32_t err = ft8_lib_rattle_bp_decode_opt(
        codeword, FTX_LDPC_N,
        g_nm_pad, 581,
        g_edge_to_toc, 528,
        g_toc_to_tov, 616,
        tls_sc.cw_pad, 176,
        tls_sc.tov_soa, 529,
        tls_sc.toc_soa, 617,
        tls_sc.tmp_c, 529,
        tls_sc.tmp_v, 617,
        tls_sc.plain_pad, 176,
        max_iters);
    memcpy(plain, tls_sc.plain_pad, FTX_LDPC_N);
    *ok = (int)err;
}

int ftx_find_candidates(const ftx_waterfall_t* wf, int num_candidates, ftx_candidate_t heap[], int min_score)
{
    pthread_once(&g_init_once, init_tables);
    if (!g_has_avx2 || !wf_fits_rattle(wf) || num_candidates <= 0 || !heap)
        return stock_ftx_find_candidates(wf, num_candidates, heap, min_score);

    size_t nb = (size_t)wf->num_blocks;
    size_t nf = (size_t)wf->num_bins;
    size_t tosr = (size_t)wf->time_osr;
    size_t fosr = (size_t)wf->freq_osr;
    size_t mag_len = nb * (size_t)wf->block_stride;
    bool is_ft4 = (wf->protocol == FTX_PROTOCOL_FT4);

    int heap_size = 0;
    for (size_t tsub = 0; tsub < tosr; ++tsub)
    {
        for (size_t fsub = 0; fsub < fosr; ++fsub)
        {
            for (int32_t toff = -10; toff < 20; ++toff)
            {
                size_t count = is_ft4
                    ? ft8_lib_rattle_ft4_sync_scores_row_opt(
                          wf->mag, mag_len, nb, nf, tosr, fosr, tsub, fsub, toff,
                          tls_sc.scores, 4096)
                    : ft8_lib_rattle_ft8_sync_scores_row_opt(
                          wf->mag, mag_len, nb, nf, tosr, fosr, tsub, fsub, toff,
                          tls_sc.scores, 4096);

                for (size_t foff = 0; foff < count; ++foff)
                {
                    int16_t score = tls_sc.scores[foff];
                    if ((int)score < min_score)
                        continue;

                    if (heap_size == num_candidates && score > heap[0].score)
                    {
                        --heap_size;
                        heap[0] = heap[heap_size];
                        heapify_down(heap, heap_size);
                    }
                    if (heap_size < num_candidates)
                    {
                        heap[heap_size].score = score;
                        heap[heap_size].time_offset = (int16_t)toff;
                        heap[heap_size].freq_offset = (int16_t)foff;
                        heap[heap_size].time_sub = (uint8_t)tsub;
                        heap[heap_size].freq_sub = (uint8_t)fsub;
                        ++heap_size;
                        heapify_up(heap, heap_size);
                    }
                }
            }
        }
    }

    int len_unsorted = heap_size;
    while (len_unsorted > 1)
    {
        ftx_candidate_t tmp = heap[len_unsorted - 1];
        heap[len_unsorted - 1] = heap[0];
        heap[0] = tmp;
        --len_unsorted;
        heapify_down(heap, len_unsorted);
    }
    return heap_size;
}

bool ftx_decode_candidate(const ftx_waterfall_t* wf, const ftx_candidate_t* cand, int max_iterations, ftx_message_t* message, ftx_decode_status_t* status)
{
    pthread_once(&g_init_once, init_tables);
    if (!g_has_avx2 || !wf_fits_rattle(wf) || !cand || !message || !status ||
        max_iterations < 0 || max_iterations > 1000 ||
        cand->time_offset < -100 || cand->time_offset > 100 ||
        cand->freq_offset < 0)
    {
        return stock_ftx_decode_candidate(wf, cand, max_iterations, message, status);
    }

    size_t nb = (size_t)wf->num_blocks;
    size_t nf = (size_t)wf->num_bins;
    size_t tosr = (size_t)wf->time_osr;
    size_t fosr = (size_t)wf->freq_osr;
    size_t tsub = (size_t)cand->time_sub;
    size_t fsub = (size_t)cand->freq_sub;
    size_t foff = (size_t)cand->freq_offset;
    size_t tones = (wf->protocol == FTX_PROTOCOL_FT4) ? 4u : 8u;
    if (tsub >= tosr || fsub >= fosr || foff + tones > nf)
        return stock_ftx_decode_candidate(wf, cand, max_iterations, message, status);

    size_t mag_len = nb * (size_t)wf->block_stride;
    int32_t err;
    if (wf->protocol == FTX_PROTOCOL_FT4)
    {
        ft8_lib_rattle_ft4_extract_norm_opt(
            wf->mag, mag_len, nb, nf, tosr, fosr, tsub, fsub,
            (int32_t)cand->time_offset, foff,
            tls_sc.log174, 174);
        err = ft8_lib_rattle_bp_decode_opt(
            tls_sc.log174, 174,
            g_nm_pad, 581,
            g_edge_to_toc, 528,
            g_toc_to_tov, 616,
            tls_sc.cw_pad, 176,
            tls_sc.tov_soa, 529,
            tls_sc.toc_soa, 617,
            tls_sc.tmp_c, 529,
            tls_sc.tmp_v, 617,
            tls_sc.plain_pad, 176,
            max_iterations);
    }
    else
    {
        err = ft8_lib_rattle_ft8_decode_candidate_opt(
            wf->mag, mag_len, nb, nf, tosr, fosr, tsub, fsub,
            (int32_t)cand->time_offset, foff,
            g_nm_pad, 581,
            g_edge_to_toc, 528,
            g_toc_to_tov, 616,
            tls_sc.log174, 174,
            tls_sc.cw_pad, 176,
            tls_sc.tov_soa, 529,
            tls_sc.toc_soa, 617,
            tls_sc.tmp_c, 529,
            tls_sc.tmp_v, 617,
            tls_sc.plain_pad, 176,
            max_iterations);
    }

    status->ldpc_errors = (int)err;
    if (status->ldpc_errors > 0)
        return false;

    uint8_t a91[FTX_LDPC_K_BYTES];
    pack_bits_91(tls_sc.plain_pad, a91);

    status->crc_extracted = ftx_extract_crc(a91);
    a91[9] &= 0xF8;
    a91[10] &= 0x00;
    status->crc_calculated = ft8_lib_rattle_compute_crc_opt(a91, FTX_LDPC_K_BYTES, g_crc14_lut, 256, 96 - 14);

    if (status->crc_extracted != status->crc_calculated)
        return false;

    message->hash = status->crc_calculated;
    if (wf->protocol == FTX_PROTOCOL_FT4)
    {
        for (int i = 0; i < 10; ++i)
            message->payload[i] = a91[i] ^ kFT4_XOR_sequence[i];
    }
    else
    {
        memcpy(message->payload, a91, 10);
    }
    return true;
}
