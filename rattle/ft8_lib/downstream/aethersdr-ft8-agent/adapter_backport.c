#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "ft8/constants.h"
#include "ft8/crc.h"
#include "ft8/decode.h"
#include "ft8/ldpc.h"

extern int stock_ftx_find_candidates(const ftx_waterfall_t* wf, int num_candidates, ftx_candidate_t heap[], int min_score);
extern bool stock_ftx_decode_candidate(const ftx_waterfall_t* wf, const ftx_candidate_t* cand, int max_iterations, ftx_message_t* message, ftx_decode_status_t* status);
extern void stock_bp_decode(float codeword[], int max_iters, uint8_t plain[], int* ok);
extern uint16_t stock_ftx_compute_crc(const uint8_t message[], int num_bits);

extern int32_t ft8_backport_compute_crc(const uint8_t* message, int32_t num_bits);
extern int32_t ft8_backport_bp_decode(const float* codeword, int32_t max_iters, uint8_t* plain, int32_t* ok);
extern int32_t ft8_backport_find_candidates(
    const uint8_t* mag, int32_t num_blocks, int32_t num_bins,
    int32_t time_osr, int32_t freq_osr, int32_t block_stride,
    int32_t protocol, int32_t num_candidates, ftx_candidate_t* heap_out, int32_t min_score);
extern int32_t ft8_backport_decode_candidate(
    const uint8_t* mag, int32_t num_blocks, int32_t num_bins,
    int32_t time_osr, int32_t freq_osr, int32_t block_stride,
    int32_t protocol, const ftx_candidate_t* cand, int32_t max_iterations,
    uint8_t* payload_out, uint16_t* hash_out,
    int32_t* ldpc_errors_out, uint16_t* crc_extracted_out, uint16_t* crc_calculated_out);

const char* ft8_demo_variant(void)
{
    return "rust-backport";
}

uint16_t ftx_compute_crc(const uint8_t message[], int num_bits)
{
    int32_t r = ft8_backport_compute_crc(message, num_bits);
    if (r < 0)
        return stock_ftx_compute_crc(message, num_bits);
    return (uint16_t)r;
}

void bp_decode(float codeword[], int max_iters, uint8_t plain[], int* ok)
{
    int32_t err = 0;
    if (ft8_backport_bp_decode(codeword, max_iters, plain, &err) < 0)
    {
        stock_bp_decode(codeword, max_iters, plain, ok);
        return;
    }
    *ok = (int)err;
}

int ftx_find_candidates(const ftx_waterfall_t* wf, int num_candidates, ftx_candidate_t heap[], int min_score)
{
    if (!wf)
        return stock_ftx_find_candidates(wf, num_candidates, heap, min_score);
    int32_t r = ft8_backport_find_candidates(
        wf->mag, wf->num_blocks, wf->num_bins,
        wf->time_osr, wf->freq_osr, wf->block_stride,
        (int32_t)wf->protocol, num_candidates, heap, min_score);
    if (r < 0)
        return stock_ftx_find_candidates(wf, num_candidates, heap, min_score);
    return (int)r;
}

bool ftx_decode_candidate(const ftx_waterfall_t* wf, const ftx_candidate_t* cand, int max_iterations, ftx_message_t* message, ftx_decode_status_t* status)
{
    if (!wf || !cand || !message || !status)
        return stock_ftx_decode_candidate(wf, cand, max_iterations, message, status);
    int32_t ldpc_err = 0;
    uint16_t crc_ext = 0, crc_calc = 0, hash = 0;
    int32_t r = ft8_backport_decode_candidate(
        wf->mag, wf->num_blocks, wf->num_bins,
        wf->time_osr, wf->freq_osr, wf->block_stride,
        (int32_t)wf->protocol, cand, max_iterations,
        message->payload, &hash, &ldpc_err, &crc_ext, &crc_calc);
    if (r < 0)
        return stock_ftx_decode_candidate(wf, cand, max_iterations, message, status);
    status->ldpc_errors = (int)ldpc_err;
    status->crc_extracted = crc_ext;
    status->crc_calculated = crc_calc;
    if (r == 1)
    {
        message->hash = hash;
        return true;
    }
    return false;
}
