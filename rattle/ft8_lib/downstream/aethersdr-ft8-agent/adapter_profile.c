#define _POSIX_C_SOURCE 200809L
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

#include "ft8/constants.h"
#include "ft8/crc.h"
#include "ft8/decode.h"
#include "ft8/ldpc.h"

extern int stock_ftx_find_candidates(const ftx_waterfall_t* wf, int num_candidates, ftx_candidate_t heap[], int min_score);
extern bool stock_ftx_decode_candidate(const ftx_waterfall_t* wf, const ftx_candidate_t* cand, int max_iterations, ftx_message_t* message, ftx_decode_status_t* status);
extern void stock_bp_decode(float codeword[], int max_iters, uint8_t plain[], int* ok);
extern uint16_t stock_ftx_compute_crc(const uint8_t message[], int num_bits);

static uint64_t g_find_ns = 0;
static uint64_t g_decode_ns = 0;
static uint64_t g_bp_ns = 0;
static uint64_t g_crc_ns = 0;
static uint64_t g_find_calls = 0;
static uint64_t g_decode_calls = 0;
static _Thread_local int tls_depth = 0;

static inline uint64_t now_ns(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC_RAW, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

const char* ft8_demo_variant(void)
{
    return "stock-profile";
}

uint16_t ftx_compute_crc(const uint8_t message[], int num_bits)
{
    int top = (tls_depth == 0);
    tls_depth++;
    uint64_t t0 = top ? now_ns() : 0;
    uint16_t r = stock_ftx_compute_crc(message, num_bits);
    if (top) g_crc_ns += now_ns() - t0;
    tls_depth--;
    return r;
}

void bp_decode(float codeword[], int max_iters, uint8_t plain[], int* ok)
{
    int top = (tls_depth == 0);
    tls_depth++;
    uint64_t t0 = top ? now_ns() : 0;
    stock_bp_decode(codeword, max_iters, plain, ok);
    if (top) g_bp_ns += now_ns() - t0;
    tls_depth--;
}

int ftx_find_candidates(const ftx_waterfall_t* wf, int num_candidates, ftx_candidate_t heap[], int min_score)
{
    int top = (tls_depth == 0);
    tls_depth++;
    uint64_t t0 = top ? now_ns() : 0;
    int r = stock_ftx_find_candidates(wf, num_candidates, heap, min_score);
    if (top)
    {
        g_find_ns += now_ns() - t0;
        g_find_calls++;
    }
    tls_depth--;
    return r;
}

bool ftx_decode_candidate(const ftx_waterfall_t* wf, const ftx_candidate_t* cand, int max_iterations, ftx_message_t* message, ftx_decode_status_t* status)
{
    int top = (tls_depth == 0);
    tls_depth++;
    uint64_t t0 = top ? now_ns() : 0;
    bool r = stock_ftx_decode_candidate(wf, cand, max_iterations, message, status);
    if (top)
    {
        g_decode_ns += now_ns() - t0;
        g_decode_calls++;
    }
    tls_depth--;
    return r;
}

__attribute__((destructor))
static void dump_profile_stats(void)
{
    const char* path = getenv("FT8_PROFILE_OUT");
    if (!path || !*path) return;
    FILE* f = fopen(path, "a");
    if (!f) return;
    uint64_t total_ns = g_find_ns + g_decode_ns + g_bp_ns + g_crc_ns;
    fprintf(f, "{\"find_ns\":%llu,\"decode_ns\":%llu,\"bp_ns\":%llu,\"crc_ns\":%llu,\"total_replaced_ns\":%llu,\"find_calls\":%llu,\"decode_calls\":%llu}\n",
            (unsigned long long)g_find_ns,
            (unsigned long long)g_decode_ns,
            (unsigned long long)g_bp_ns,
            (unsigned long long)g_crc_ns,
            (unsigned long long)total_ns,
            (unsigned long long)g_find_calls,
            (unsigned long long)g_decode_calls);
    fclose(f);
}
