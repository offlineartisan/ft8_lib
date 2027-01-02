#define _POSIX_C_SOURCE 200809L
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <math.h>
#include <stdbool.h>

#include "ft8/text.h"
#include "ft8/encode.h"
#include "ft8/constants.h"
#include "ft8/decode.h"
#include "ft8/ldpc.h"

#include "fft/kiss_fftr.h"
#include "common/common.h"
#include "ft8/message.h"

#define LOG_LEVEL LOG_INFO
#include "ft8/debug.h"

// void convert_8bit_to_6bit(uint8_t* dst, const uint8_t* src, int nBits)
// {
//     // Zero-fill the destination array as we will only be setting bits later
//     for (int j = 0; j < (nBits + 5) / 6; ++j)
//     {
//         dst[j] = 0;
//     }

//     // Set the relevant bits
//     uint8_t mask_src = (1 << 7);
//     uint8_t mask_dst = (1 << 5);
//     for (int i = 0, j = 0; nBits > 0; --nBits)
//     {
//         if (src[i] & mask_src)
//         {
//             dst[j] |= mask_dst;
//         }
//         mask_src >>= 1;
//         if (mask_src == 0)
//         {
//             mask_src = (1 << 7);
//             ++i;
//         }
//         mask_dst >>= 1;
//         if (mask_dst == 0)
//         {
//             mask_dst = (1 << 5);
//             ++j;
//         }
//     }
// }

/*
bool test1() {
    //const char *msg = "CQ DL7ACA JO40"; // 62, 32, 32, 49, 37, 27, 59, 2, 30, 19, 49, 16
    const char *msg = "VA3UG   F1HMR 73"; // 52, 54, 60, 12, 55, 54, 7, 19, 2, 23, 59, 16
    //const char *msg = "RA3Y VE3NLS 73";   // 46, 6, 32, 22, 55, 20, 11, 32, 53, 23, 59, 16
    uint8_t a72[9];

    int rc = packmsg(msg, a72);
    if (rc < 0) return false;

    LOG(LOG_INFO, "8-bit packed: ");
    for (int i = 0; i < 9; ++i) {
        LOG(LOG_INFO, "%02x ", a72[i]);
    }
    LOG(LOG_INFO, "\n");

    uint8_t a72_6bit[12];
    convert_8bit_to_6bit(a72_6bit, a72, 72);
    LOG(LOG_INFO, "6-bit packed: ");
    for (int i = 0; i < 12; ++i) {
        LOG(LOG_INFO, "%d ", a72_6bit[i]);
    }
    LOG(LOG_INFO, "\n");

    char msg_out_raw[14];
    unpack(a72, msg_out_raw);

    char msg_out[14];
    fmtmsg(msg_out, msg_out_raw);
    LOG(LOG_INFO, "msg_out = [%s]\n", msg_out);
    return true;
}


void test2() {
    uint8_t test_in[11] = { 0xF1, 0x02, 0x03, 0x04, 0x05, 0x60, 0x70, 0x80, 0x90, 0xA0, 0xFF };
    uint8_t test_out[22];

    encode174(test_in, test_out);

    for (int j = 0; j < 22; ++j) {
        LOG(LOG_INFO, "%02x ", test_out[j]);
    }
    LOG(LOG_INFO, "\n");
}


void test3() {
    uint8_t test_in2[10] = { 0x11, 0x00, 0x00, 0x00, 0x00, 0x0E, 0x10, 0x04, 0x01, 0x00 };
    uint16_t crc1 = ftx_compute_crc(test_in2, 76);  // Calculate CRC of 76 bits only
    LOG(LOG_INFO, "CRC: %04x\n", crc1);            // should be 0x0708
}
*/

static int g_test_failures = 0;

#define CHECK(condition)                                        \
    if (!(condition))                                           \
    {                                                           \
        printf("FAIL! Condition \'" #condition "' failed\n\n"); \
        ++g_test_failures;                                      \
        return;                                                 \
    }

#define CHECK_EQ_VAL(this, that)                                      \
    if ((this) != (that))                                             \
    {                                                                 \
        printf("FAIL! Expected " #this " (%d) == " #that " (%d)\n\n", \
            (this), (that));                                          \
        ++g_test_failures;                                            \
        return;                                                       \
    }

#define TEST_END printf("Test OK\n\n")

#define CALLSIGN_HASHTABLE_SIZE 256

struct
{
    char callsign[12];
    uint32_t hash;
} callsign_hashtable[CALLSIGN_HASHTABLE_SIZE];

void hashtable_init(void)
{
    // for (int idx = 0; idx < CALLSIGN_HASHTABLE_SIZE; ++idx)
    // {
    //     callsign_hashtable[idx]->callsign[0] = '\0';
    // }
    memset(callsign_hashtable, 0, sizeof(callsign_hashtable));
}

void hashtable_add(const char* callsign, uint32_t hash)
{
    int idx_hash = (hash * 23) % CALLSIGN_HASHTABLE_SIZE;
    while (callsign_hashtable[idx_hash].callsign[0] != '\0')
    {
        if ((callsign_hashtable[idx_hash].hash == hash) && (0 == strcmp(callsign_hashtable[idx_hash].callsign, callsign)))
        {
            LOG(LOG_DEBUG, "Found a duplicate [%s]\n", callsign);
            return;
        }
        else
        {
            LOG(LOG_DEBUG, "Hash table clash!\n");
            // Move on to check the next entry in hash table
            idx_hash = (idx_hash + 1) % CALLSIGN_HASHTABLE_SIZE;
        }
    }
    strncpy(callsign_hashtable[idx_hash].callsign, callsign, 11);
    callsign_hashtable[idx_hash].callsign[11] = '\0';
    callsign_hashtable[idx_hash].hash = hash;
}

bool hashtable_lookup(ftx_callsign_hash_type_t hash_type, uint32_t hash, char* callsign)
{
    uint32_t hash_mask = (hash_type == FTX_CALLSIGN_HASH_10_BITS) ? 0x3FFu : (hash_type == FTX_CALLSIGN_HASH_12_BITS ? 0xFFFu : 0x3FFFFFu);
    int idx_hash = (hash * 23) % CALLSIGN_HASHTABLE_SIZE;
    while (callsign_hashtable[idx_hash].callsign[0] != '\0')
    {
        if ((callsign_hashtable[idx_hash].hash & hash_mask) == hash)
        {
            strcpy(callsign, callsign_hashtable[idx_hash].callsign);
            return true;
        }
        // Move on to check the next entry in hash table
        idx_hash = (idx_hash + 1) % CALLSIGN_HASHTABLE_SIZE;
    }
    callsign[0] = '\0';
    return false;
}

ftx_callsign_hash_interface_t hash_if = {
    .lookup_hash = hashtable_lookup,
    .save_hash = hashtable_add
};

void test_std_msg(const char* call_to_tx, ftx_field_t to_field, const char* call_de_tx, ftx_field_t de_field, const char* extra_tx, ftx_field_t extra_field)
{
    ftx_message_t msg;
    ftx_message_init(&msg);

    ftx_message_rc_t rc_encode = ftx_message_encode_std(&msg, &hash_if, call_to_tx, call_de_tx, extra_tx);
    printf("Encoded [%s] [%s] [%s]\n", call_to_tx, call_de_tx, extra_tx);
    CHECK_EQ_VAL(rc_encode, FTX_MESSAGE_RC_OK);

    char call_to_arr[14];
    char call_de_arr[14];
    char extra[14];
    char *call_to = call_to_arr;
    char *call_de = call_de_arr;
    ftx_field_t types[FTX_MAX_MESSAGE_FIELDS];
    ftx_message_rc_t rc_decode = ftx_message_decode_std(&msg, &hash_if, call_to, call_de, extra, types);
    CHECK_EQ_VAL(rc_decode, FTX_MESSAGE_RC_OK);
    printf("Decoded [%s] [%s] [%s]\n", call_to, call_de, extra);
    call_to = trim_brackets(call_to);
    call_de = trim_brackets(call_de);
    CHECK_EQ_VAL(0, strcmp(call_to, call_to_tx));
    CHECK_EQ_VAL(0, strcmp(call_de, call_de_tx));
    CHECK_EQ_VAL(0, strcmp(extra, extra_tx));
    CHECK_EQ_VAL(to_field, types[0]);
    CHECK_EQ_VAL(de_field, types[1]);
    CHECK_EQ_VAL(extra_field, types[2]);
    TEST_END;
}

void test_msg(const char* message_text, ftx_message_type_t expected_type, const char* expected, ftx_callsign_hash_interface_t* hash_if)
{
    printf("Testing [%s]\n", message_text);

    ftx_message_t msg;
    ftx_message_init(&msg);

    ftx_message_rc_t rc_encode = ftx_message_encode(&msg, hash_if, message_text);
    CHECK_EQ_VAL(rc_encode, FTX_MESSAGE_RC_OK);
    CHECK_EQ_VAL(expected_type, ftx_message_get_type(&msg));

    char message_decoded[12 + 12 + 20];
    ftx_message_offsets_t offsets;
    ftx_message_rc_t rc_decode = ftx_message_decode(&msg, hash_if, message_decoded, &offsets);
    CHECK_EQ_VAL(rc_decode, FTX_MESSAGE_RC_OK);
    printf("Decoded [%s]; offsets %d:%d %d:%d %d:%d\n", message_decoded,
        offsets.offsets[0], offsets.types[0], offsets.offsets[1], offsets.types[1], offsets.offsets[2], offsets.types[2]);
    CHECK_EQ_VAL(0, strcmp(expected, message_decoded));
    // TODO check offsets
    TEST_END;
}

#define SIZEOF_ARRAY(x) (sizeof(x) / sizeof((x)[0]))

static void encode_ldpc_174_ref(const uint8_t msg91[FTX_LDPC_K_BYTES], uint8_t bits174[FTX_LDPC_N])
{
    for (int i = 0; i < FTX_LDPC_K; ++i)
    {
        bits174[i] = (msg91[i / 8] & (0x80u >> (i % 8))) ? 1u : 0u;
    }
    for (int m = 0; m < FTX_LDPC_M; ++m)
    {
        uint8_t p = 0;
        for (int b = 0; b < FTX_LDPC_K_BYTES; ++b)
        {
            uint8_t x = msg91[b] & kFTX_LDPC_generator[m][b];
            while (x)
            {
                p ^= (x & 1u);
                x >>= 1;
            }
        }
        bits174[FTX_LDPC_K + m] = p;
    }
}

static void test_bp_decode(void)
{
    printf("Testing bp_decode...\n");

    const uint8_t msg91[FTX_LDPC_K_BYTES] = {
        0xA5, 0x5A, 0x3C, 0xC3, 0x0F, 0xF0, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xE0
    };
    uint8_t expected[FTX_LDPC_N];
    encode_ldpc_174_ref(msg91, expected);

    // 1. Clean high-SNR codeword (converges immediately on iter 0)
    float llr[FTX_LDPC_N];
    uint8_t plain[FTX_LDPC_N];
    int errors = -1;
    for (int i = 0; i < FTX_LDPC_N; ++i)
    {
        llr[i] = expected[i] ? 6.0f : -6.0f;
    }
    bp_decode(llr, 25, plain, &errors);
    CHECK_EQ_VAL(errors, 0);
    CHECK_EQ_VAL(memcmp(plain, expected, FTX_LDPC_N), 0);

    // 2. Corrupted codeword with bit flips across degree-6 and degree-7 checks (requires multi-iter BP)
    // Flip 8 spread bits (weak wrong-sign LLRs) while keeping remaining bits moderately confident
    const int flip_idx[] = { 0, 17, 35, 58, 91, 114, 141, 170 };
    for (int i = 0; i < FTX_LDPC_N; ++i)
    {
        llr[i] = expected[i] ? 3.5f : -3.5f;
    }
    for (size_t k = 0; k < SIZEOF_ARRAY(flip_idx); ++k)
    {
        int idx = flip_idx[k];
        llr[idx] = expected[idx] ? -1.2f : 1.2f;
    }
    bp_decode(llr, 25, plain, &errors);
    CHECK_EQ_VAL(errors, 0);
    CHECK_EQ_VAL(memcmp(plain, expected, FTX_LDPC_N), 0);

    // 3. Saturated LLRs exceeding +/-4.97*2 = +/-9.94f (tests fast_tanh clamp at +/-4.97f)
    // With strong +/-18.0f on reliable bits and weak wrong sign on 4 bits, BP must still recover all bits
    const int sat_flips[] = { 3, 44, 96, 152 };
    for (int i = 0; i < FTX_LDPC_N; ++i)
    {
        llr[i] = expected[i] ? 18.0f : -18.0f;
    }
    for (size_t k = 0; k < SIZEOF_ARRAY(sat_flips); ++k)
    {
        int idx = sat_flips[k];
        llr[idx] = expected[idx] ? -0.5f : 0.5f;
    }
    bp_decode(llr, 25, plain, &errors);
    CHECK_EQ_VAL(errors, 0);
    CHECK_EQ_VAL(memcmp(plain, expected, FTX_LDPC_N), 0);

    // 4. All-zero LLR input must abort immediately (prohibited all-zero codeword)
    memset(llr, 0, sizeof(llr));
    bp_decode(llr, 25, plain, &errors);
    CHECK_EQ_VAL(errors, FTX_LDPC_M);

    // 5. Parity check against ldpc_decode on deterministic pseudo-random non-converging LLR vectors
    //    (moderate range and saturated range > +/-9.94f to exercise both fast_tanh clamp paths)
    uint32_t rng = 0x13579BDFu;
    for (int scale_idx = 0; scale_idx < 2; ++scale_idx)
    {
        float scale = (scale_idx == 0) ? 2.5f : 14.0f;
        for (int i = 0; i < FTX_LDPC_N; ++i)
        {
            rng = rng * 1664525u + 1013904223u;
            float u = ((float)(int32_t)(rng >> 8) / 8388608.0f) - 1.0f;
            llr[i] = u * scale;
        }
        uint8_t plain_ref[FTX_LDPC_N];
        int errors_ref = -1;
        // ldpc_decode checks parity AFTER each iter (9 updates), bp_decode checks BEFORE each iter (10 iters = 9 updates)
        bp_decode(llr, 10, plain, &errors);
        ldpc_decode(llr, 9, plain_ref, &errors_ref);
        CHECK(errors > 0);
        CHECK_EQ_VAL(memcmp(plain, plain_ref, FTX_LDPC_N), 0);
    }

    // 6. max_iters == 0 must leave errors == FTX_LDPC_M
    errors = -1;
    bp_decode(llr, 0, plain, &errors);
    CHECK_EQ_VAL(errors, FTX_LDPC_M);

    TEST_END;
}

static int ref_sync_score(const ftx_waterfall_t* wf, const ftx_candidate_t* cand)
{
    int score = 0;
    int num_average = 0;
    bool is_ft4 = (wf->protocol == FTX_PROTOCOL_FT4);
    int num_sync = is_ft4 ? FT4_NUM_SYNC : FT8_NUM_SYNC;
    int sync_len = is_ft4 ? FT4_LENGTH_SYNC : FT8_LENGTH_SYNC;
    int sync_offset = is_ft4 ? FT4_SYNC_OFFSET : FT8_SYNC_OFFSET;
    int block_base = is_ft4 ? 1 : 0;
    int max_sm = is_ft4 ? 3 : 7;
    int sub_base = ((cand->time_sub * wf->freq_osr) + cand->freq_sub) * wf->num_bins + cand->freq_offset;

    for (int m = 0; m < num_sync; ++m)
    {
        for (int k = 0; k < sync_len; ++k)
        {
            int block = block_base + (sync_offset * m) + k;
            int block_abs = cand->time_offset + block;
            if (block_abs < 0)
            {
                continue;
            }
            if (block_abs >= wf->num_blocks)
            {
                break;
            }
            const WF_ELEM_T* p = wf->mag + (block_abs * wf->block_stride) + sub_base;
            int sm = is_ft4 ? kFT4_Costas_pattern[m][k] : kFT8_Costas_pattern[k];
            if (sm > 0)
            {
                score += WF_ELEM_MAG_INT(p[sm]) - WF_ELEM_MAG_INT(p[sm - 1]);
                ++num_average;
            }
            if (sm < max_sm)
            {
                score += WF_ELEM_MAG_INT(p[sm]) - WF_ELEM_MAG_INT(p[sm + 1]);
                ++num_average;
            }
            if ((k > 0) && (block_abs > 0))
            {
                score += WF_ELEM_MAG_INT(p[sm]) - WF_ELEM_MAG_INT(p[sm - wf->block_stride]);
                ++num_average;
            }
            if (((k + 1) < sync_len) && ((block_abs + 1) < wf->num_blocks))
            {
                score += WF_ELEM_MAG_INT(p[sm]) - WF_ELEM_MAG_INT(p[sm + wf->block_stride]);
                ++num_average;
            }
        }
    }
    if (num_average > 0)
    {
        score /= num_average;
    }
    return score;
}

static void stamp_costas(ftx_waterfall_t* wf, int time_offset, int freq_offset, int time_sub, int freq_sub, uint8_t amp)
{
    bool is_ft4 = (wf->protocol == FTX_PROTOCOL_FT4);
    int num_sync = is_ft4 ? FT4_NUM_SYNC : FT8_NUM_SYNC;
    int sync_len = is_ft4 ? FT4_LENGTH_SYNC : FT8_LENGTH_SYNC;
    int sync_offset = is_ft4 ? FT4_SYNC_OFFSET : FT8_SYNC_OFFSET;
    int block_base = is_ft4 ? 1 : 0;
    int sub_base = ((time_sub * wf->freq_osr) + freq_sub) * wf->num_bins;

    for (int m = 0; m < num_sync; ++m)
    {
        for (int k = 0; k < sync_len; ++k)
        {
            int block_abs = time_offset + block_base + (sync_offset * m) + k;
            if (block_abs < 0 || block_abs >= wf->num_blocks)
            {
                continue;
            }
            int sm = is_ft4 ? kFT4_Costas_pattern[m][k] : kFT8_Costas_pattern[k];
            wf->mag[block_abs * wf->block_stride + sub_base + freq_offset + sm] = amp;
        }
    }
}

static void test_find_candidates(void)
{
    printf("Testing ftx_find_candidates (FT8, FT4, boundaries)...\n");

    // FT8 waterfall with 85 blocks, 2x2 OSR, 75 bins (exercises full 32-bin tiles + partial tail tile)
    ftx_waterfall_t wf;
    wf.max_blocks = 85;
    wf.num_blocks = 85;
    wf.num_bins = 75;
    wf.time_osr = 2;
    wf.freq_osr = 2;
    wf.block_stride = wf.time_osr * wf.freq_osr * wf.num_bins;
    wf.protocol = FTX_PROTOCOL_FT8;
    size_t n_elems = (size_t)wf.max_blocks * (size_t)wf.block_stride;
    wf.mag = (WF_ELEM_T*)malloc(n_elems * sizeof(WF_ELEM_T));
    CHECK(wf.mag != NULL);

    uint32_t rng = 0x2468ACE0u;
    for (size_t i = 0; i < n_elems; ++i)
    {
        rng = rng * 1664525u + 1013904223u;
        wf.mag[i] = (WF_ELEM_T)(40u + ((rng >> 24) & 31u));
    }

    // Plant 4 FT8 Costas signals: negative time_offset, interior, late time_offset, max freq edge
    stamp_costas(&wf, -5, 0, 0, 0, 220);
    stamp_costas(&wf, 3, 25, 1, 0, 235);
    stamp_costas(&wf, 14, 48, 0, 1, 210);
    stamp_costas(&wf, 1, 67, 1, 1, 245);

    ftx_candidate_t heap[24];
    int n_found = ftx_find_candidates(&wf, 24, heap, 10);
    // Count how many candidates have ref_sync_score >= 10 (capped at 24)
    int ref_ge10 = 0;
    for (int ts = 0; ts < wf.time_osr; ++ts)
    {
        for (int fs = 0; fs < wf.freq_osr; ++fs)
        {
            for (int to = -10; to < 20; ++to)
            {
                for (int fo = 0; fo + 7 < wf.num_bins; ++fo)
                {
                    ftx_candidate_t c = { 0, (int16_t)to, (int16_t)fo, (uint8_t)ts, (uint8_t)fs };
                    if (ref_sync_score(&wf, &c) >= 10)
                    {
                        ++ref_ge10;
                    }
                }
            }
        }
    }
    int expected_n = (ref_ge10 < 24) ? ref_ge10 : 24;
    CHECK_EQ_VAL(n_found, expected_n);
    for (int i = 0; i < n_found; ++i)
    {
        int expected_score = ref_sync_score(&wf, &heap[i]);
        CHECK_EQ_VAL((int)heap[i].score, expected_score);
        CHECK(heap[i].score >= 10);
        if (i > 0)
        {
            CHECK(heap[i - 1].score >= heap[i].score);
        }
    }
    // Strongest planted signal at (1, 67, 1, 1) must be top candidate
    CHECK_EQ_VAL((int)heap[0].time_offset, 1);
    CHECK_EQ_VAL((int)heap[0].freq_offset, 67);
    CHECK_EQ_VAL((int)heap[0].time_sub, 1);
    CHECK_EQ_VAL((int)heap[0].freq_sub, 1);

    // Exact boundary threshold check: uniform background 50 with one signal at +10 -> exact score == 10
    memset(wf.mag, 50, n_elems * sizeof(WF_ELEM_T));
    stamp_costas(&wf, 2, 18, 0, 0, 60);
    int n_exact = ftx_find_candidates(&wf, 8, heap, 10);
    CHECK_EQ_VAL(n_exact, 1);
    CHECK_EQ_VAL((int)heap[0].score, 10);
    CHECK_EQ_VAL((int)heap[0].time_offset, 2);
    CHECK_EQ_VAL((int)heap[0].freq_offset, 18);
    // Raising min_score to 11 must reject the exact score == 10 signal
    CHECK_EQ_VAL(ftx_find_candidates(&wf, 8, heap, 11), 0);

    // min_score <= 0 path (exercises negative raw sum truncating to 0)
    ftx_candidate_t heap_zero[12];
    int n_zero = ftx_find_candidates(&wf, 12, heap_zero, 0);
    CHECK_EQ_VAL(n_zero, 12);
    for (int i = 0; i < n_zero; ++i)
    {
        CHECK_EQ_VAL((int)heap_zero[i].score, ref_sync_score(&wf, &heap_zero[i]));
    }

    // num_blocks == 0 path (num_average == 0 -> all scores 0)
    wf.num_blocks = 0;
    int n_empty_pos = ftx_find_candidates(&wf, 8, heap, 10);
    CHECK_EQ_VAL(n_empty_pos, 0);
    int n_empty_zero = ftx_find_candidates(&wf, 8, heap, 0);
    CHECK_EQ_VAL(n_empty_zero, 8);
    CHECK_EQ_VAL((int)heap[0].score, 0);

    // FT4 protocol check
    wf.num_blocks = 85;
    wf.protocol = FTX_PROTOCOL_FT4;
    for (size_t i = 0; i < n_elems; ++i)
    {
        rng = rng * 1664525u + 1013904223u;
        wf.mag[i] = (WF_ELEM_T)(40u + ((rng >> 24) & 31u));
    }
    stamp_costas(&wf, -2, 12, 0, 1, 240);
    stamp_costas(&wf, 5, 71, 1, 0, 225);

    int n_ft4 = ftx_find_candidates(&wf, 16, heap, 10);
    CHECK(n_ft4 > 0);
    for (int i = 0; i < n_ft4; ++i)
    {
        CHECK_EQ_VAL((int)heap[i].score, ref_sync_score(&wf, &heap[i]));
    }
    CHECK_EQ_VAL((int)heap[0].time_offset, -2);
    CHECK_EQ_VAL((int)heap[0].freq_offset, 12);

    free(wf.mag);
    TEST_END;
}

int main()
{
    // test1();
    // test4();
    const char* callsigns[] = { "YL3JG", "W1A", "W1A/R", "W5AB", "W8ABC", "DE6ABC", "DE6ABC/R", "DE7AB", "DE9A", "3DA0X", "3DA0XYZ", "3DA0XYZ/R", "3XZ0AB", "3XZ0A", "CQ1CQ" };
    const char* tokens[] = { "CQ", "QRZ", "CQ 123", "CQ 000", "CQ POTA", "CQ SA", "CQ O", "CQ ASD" };
    const ftx_field_t token_types[] = { FTX_FIELD_TOKEN, FTX_FIELD_TOKEN, FTX_FIELD_TOKEN_WITH_ARG, FTX_FIELD_TOKEN_WITH_ARG, FTX_FIELD_TOKEN_WITH_ARG, FTX_FIELD_TOKEN_WITH_ARG, FTX_FIELD_TOKEN_WITH_ARG, FTX_FIELD_TOKEN_WITH_ARG };
    const char* grids[] = { "KO26", "RR99", "AA00", "RR09", "AA01", "RRR", "RR73", "73", "R+10", "R+05", "R-12", "R-02", "+10", "+05", "-02", "-02", "" };
    const ftx_field_t grid_types[] = { FTX_FIELD_GRID, FTX_FIELD_GRID, FTX_FIELD_GRID, FTX_FIELD_GRID, FTX_FIELD_GRID, FTX_FIELD_TOKEN, FTX_FIELD_TOKEN, FTX_FIELD_TOKEN, FTX_FIELD_RST, FTX_FIELD_RST, FTX_FIELD_RST, FTX_FIELD_RST, FTX_FIELD_RST, FTX_FIELD_RST, FTX_FIELD_RST, FTX_FIELD_RST, FTX_FIELD_NONE };

    for (int idx_grid = 0; idx_grid < SIZEOF_ARRAY(grids); ++idx_grid)
    {
        for (int idx_callsign = 0; idx_callsign < SIZEOF_ARRAY(callsigns); ++idx_callsign)
        {
            for (int idx_callsign2 = 0; idx_callsign2 < SIZEOF_ARRAY(callsigns); ++idx_callsign2)
            {
                test_std_msg(callsigns[idx_callsign], FTX_FIELD_CALL, callsigns[idx_callsign2], FTX_FIELD_CALL, grids[idx_grid], grid_types[idx_grid]);
            }
        }
        for (int idx_token = 0; idx_token < SIZEOF_ARRAY(tokens); ++idx_token)
        {
            for (int idx_callsign2 = 0; idx_callsign2 < SIZEOF_ARRAY(callsigns); ++idx_callsign2)
            {
                test_std_msg(tokens[idx_token], token_types[idx_token], callsigns[idx_callsign2], FTX_FIELD_CALL, grids[idx_grid], grid_types[idx_grid]);
            }
        }
    }
    test_msg("CQ K7IHZ DM43", FTX_MESSAGE_TYPE_STANDARD,
             "CQ K7IHZ DM43", &hash_if);
    test_msg("CQ EA8/G5LSI", FTX_MESSAGE_TYPE_NONSTD_CALL,
             "CQ EA8/G5LSI", &hash_if);
    test_msg("EA8/G5LSI R2RFE RR73", FTX_MESSAGE_TYPE_STANDARD,
             "<EA8/G5LSI> R2RFE RR73", &hash_if);
    test_msg("R2RFE/P EA8/G5LSI R+12", FTX_MESSAGE_TYPE_STANDARD,
             "R2RFE/P <EA8/G5LSI> R+12", &hash_if);
    test_msg("TNX BOB 73 GL", FTX_MESSAGE_TYPE_FREE_TEXT,
             "TNX BOB 73 GL", &hash_if); // message with 4 tokens must be free text
    test_msg("TNX BOB 73", FTX_MESSAGE_TYPE_STANDARD,
             "<TNX> <BOB> 73", &hash_if); // can't distinguish special callsigns from other tokens
    test_msg("CQ YL/LB2JK KO16sw", FTX_MESSAGE_TYPE_NONSTD_CALL,
             "CQ YL/LB2JK", &hash_if); // grid not allowed with nonstandard call
    test_msg("CQ POTA YL/LB2JK KO16sw", FTX_MESSAGE_TYPE_NONSTD_CALL,
             "CQ YL/LB2JK", &hash_if); // CQ modifier not allowed with nonstandard call
    test_msg("CQ JA LB2JK JO59", FTX_MESSAGE_TYPE_STANDARD,
             "CQ JA LB2JK JO59", &hash_if);
    test_msg("CQ 123 LB2JK JO59", FTX_MESSAGE_TYPE_STANDARD,
             "CQ 123 LB2JK JO59", &hash_if);

    test_bp_decode();
    test_find_candidates();

    return (g_test_failures == 0) ? 0 : 1;
}
