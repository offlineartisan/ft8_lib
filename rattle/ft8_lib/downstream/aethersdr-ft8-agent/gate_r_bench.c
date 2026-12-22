#define _POSIX_C_SOURCE 200809L
#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "ft8/constants.h"
#include "ft8/decode.h"
#include "ft8/ldpc.h"
#include "common/monitor.h"
#include "common/wave.h"

/* Direct Gate R C ABI benchmark linking against libft8.so.
 * Loads a 12 kHz off-air FT8 WAV, builds its waterfall once, then times:
 *   - ftx_find_candidates (Costas sync search)
 *   - ftx_decode_candidate (LLR extract + normalize + LDPC BP + CRC across all candidates)
 *   - combined decode stage (find + decode)
 */

static inline uint64_t now_ns(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC_RAW, &ts);
    return (uint64_t)ts.tv_sec * 1000000000ULL + (uint64_t)ts.tv_nsec;
}

int main(int argc, char** argv)
{
    if (argc < 3)
    {
        fprintf(stderr, "Usage: %s <wav_path> <iters>\n", argv[0]);
        return 1;
    }
    const char* wav_path = argv[1];
    int iters = atoi(argv[2]);
    if (iters < 1) iters = 1;

    static float audio[15 * 12000];
    int nsamples = 15 * 12000;
    int rate = 0;
    if (load_wav(audio, &nsamples, &rate, wav_path) < 0 || rate != 12000)
    {
        fprintf(stderr, "Cannot load 12 kHz wav: %s\n", wav_path);
        return 1;
    }

    monitor_config_t mcfg = {
        .f_min = 200,
        .f_max = 3000,
        .sample_rate = 12000,
        .time_osr = 2,
        .freq_osr = 2,
        .protocol = FTX_PROTOCOL_FT8
    };
    monitor_t mon;
    monitor_init(&mon, &mcfg);
    for (int frame = 0; frame + mon.block_size <= nsamples; frame += mon.block_size)
        monitor_process(&mon, audio + frame);

    const int max_cand = 140;
    const int min_score = 10;
    const int ldpc_iters = 25;
    ftx_candidate_t cands[140];

    /* Warmup */
    int ncand = ftx_find_candidates(&mon.wf, max_cand, cands, min_score);
    int decoded_ok = 0;
    for (int i = 0; i < ncand; ++i)
    {
        ftx_message_t msg;
        ftx_decode_status_t st;
        if (ftx_decode_candidate(&mon.wf, &cands[i], ldpc_iters, &msg, &st))
            decoded_ok++;
    }

    uint64_t t0 = now_ns();
    int sink = 0;
    for (int it = 0; it < iters; ++it)
    {
        ncand = ftx_find_candidates(&mon.wf, max_cand, cands, min_score);
        sink += ncand;
    }
    uint64_t t1 = now_ns();

    int dec_total = 0;
    uint64_t t2 = now_ns();
    for (int it = 0; it < iters; ++it)
    {
        for (int i = 0; i < ncand; ++i)
        {
            ftx_message_t msg;
            ftx_decode_status_t st;
            if (ftx_decode_candidate(&mon.wf, &cands[i], ldpc_iters, &msg, &st))
                dec_total++;
        }
    }
    uint64_t t3 = now_ns();

    const char* (*variant_fn)(void) = (const char* (*)(void))dlsym(RTLD_DEFAULT, "ft8_demo_variant");
    const char* variant = variant_fn ? variant_fn() : "stock";

    double find_us = (double)(t1 - t0) / (1000.0 * (double)iters);
    double decode_us = (double)(t3 - t2) / (1000.0 * (double)iters);
    printf("{\"variant\":\"%s\",\"ncand\":%d,\"decoded_ok\":%d,\"find_us\":%.3f,\"decode_us\":%.3f,\"total_us\":%.3f,\"sink\":%d}\n",
           variant, ncand, decoded_ok, find_us, decode_us, find_us + decode_us, sink + dec_total);

    monitor_free(&mon);
    return 0;
}
