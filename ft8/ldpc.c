//
// LDPC decoder for FT8.
//
// given a 174-bit codeword as an array of log-likelihood of zero,
// return a 174-bit corrected codeword, or zero-length array.
// last 87 bits are the (systematic) plain-text.
// this is an implementation of the sum-product algorithm
// from Sarah Johnson's Iterative Error Correction book.
// codeword[i] = log ( P(x=0) / P(x=1) )
//

#include "ldpc.h"
#include "constants.h"

#include <stdio.h>
#include <math.h>
#include <stdlib.h>
#include <stdbool.h>
#include <string.h>

static int ldpc_check(uint8_t codeword[]);
static float fast_tanh(float x);
static float fast_atanh(float x);

// Variable-to-edge index map derived from kFTX_LDPC_Nm and kFTX_LDPC_Mn.
// Check nodes are grouped by degree in structure-of-arrays layout inside edge[528]:
//   - 59 degree-6 checks (padded to 60 lanes): edge[k * 60 + c], k in 0..5, c in 0..58
//   - 24 degree-7 checks (24 lanes):           edge[360 + k * 24 + c], k in 0..6, c in 0..23
// Within each check, edge slots 0..(deg-1) preserve exact kFTX_LDPC_Nm[m] order.
// Regenerable from ft8/constants.c (see test_ldpc_edge_table in test/test.c).
#define LDPC_NUM_DEG6_CHECKS 59
#define LDPC_DEG6_STRIDE     60
#define LDPC_NUM_DEG7_CHECKS 24
#define LDPC_DEG7_OFFSET     (6 * LDPC_DEG6_STRIDE)
#define LDPC_EDGE_BUF_LEN    (LDPC_DEG7_OFFSET + 7 * LDPC_NUM_DEG7_CHECKS)

static const uint16_t kLDPC_var_edge[FTX_LDPC_N][3] = {
    { 9, 374, 49 }, { 15, 376, 42 }, { 21, 39, 54 }, { 360, 29, 398 }, { 0, 362, 41 }, { 1, 3, 36 },
    { 2, 371, 31 }, { 361, 364, 12 }, { 4, 37, 55 }, { 5, 379, 381 }, { 363, 11, 45 }, { 6, 23, 378 },
    { 7, 24, 99 }, { 365, 20, 28 }, { 8, 43, 383 }, { 10, 17, 53 }, { 366, 50, 58 }, { 368, 35, 56 },
    { 13, 370, 22 }, { 14, 19, 373 }, { 369, 26, 52 }, { 16, 38, 47 }, { 18, 32, 44 }, { 61, 25, 114 },
    { 385, 372, 57 }, { 375, 33, 109 }, { 400, 34, 110 }, { 377, 48, 382 }, { 89, 46, 406 }, { 88, 380, 174 },
    { 384, 80, 40 }, { 60, 63, 108 }, { 62, 69, 96 }, { 386, 104, 106 }, { 64, 394, 27 }, { 65, 392, 79 },
    { 387, 390, 112 }, { 66, 73, 117 }, { 67, 77, 101 }, { 388, 94, 115 }, { 389, 93, 424 }, { 68, 116, 118 },
    { 70, 78, 402 }, { 71, 81, 403 }, { 367, 393, 169 }, { 72, 82, 397 }, { 74, 76, 113 }, { 75, 401, 159 },
    { 395, 95, 105 }, { 83, 91, 404 }, { 84, 399, 51 }, { 85, 422, 30 }, { 396, 98, 405 }, { 86, 97, 102 },
    { 391, 92, 155 }, { 423, 154, 103 }, { 446, 107, 111 }, { 136, 419, 407 }, { 408, 128, 418 }, { 120, 428, 431 },
    { 121, 143, 448 }, { 122, 137, 472 }, { 409, 139, 157 }, { 123, 415, 144 }, { 410, 421, 177 }, { 124, 426, 429 },
    { 125, 411, 152 }, { 126, 149, 158 }, { 127, 420, 100 }, { 412, 134, 425 }, { 413, 132, 164 }, { 129, 168, 234 },
    { 130, 442, 172 }, { 414, 135, 455 }, { 131, 161, 178 }, { 416, 145, 173 }, { 133, 146, 153 }, { 434, 417, 219 },
    { 138, 140, 176 }, { 141, 445, 229 }, { 438, 142, 151 }, { 436, 87, 427 }, { 433, 441, 148 }, { 90, 453, 430 },
    { 156, 449, 167 }, { 470, 162, 452 }, { 435, 163, 166 }, { 437, 165, 454 }, { 440, 450, 170 }, { 443, 444, 175 },
    { 432, 447, 451 }, { 456, 194, 225 }, { 180, 457, 227 }, { 181, 199, 224 }, { 182, 212, 279 }, { 480, 242, 481 },
    { 183, 474, 226 }, { 458, 200, 171 }, { 184, 211, 237 }, { 185, 467, 206 }, { 459, 468, 222 }, { 186, 461, 221 },
    { 187, 228, 230 }, { 460, 193, 294 }, { 246, 491, 473 }, { 188, 189, 235 }, { 482, 245, 249 }, { 190, 216, 223 },
    { 462, 213, 218 }, { 191, 466, 150 }, { 439, 475, 479 }, { 192, 197, 477 }, { 464, 195, 208 }, { 484, 488, 204 },
    { 240, 210, 496 }, { 253, 276, 290 }, { 465, 202, 478 }, { 196, 203, 264 }, { 252, 263, 283 }, { 198, 469, 209 },
    { 251, 489, 278 }, { 241, 471, 297 }, { 485, 248, 339 }, { 201, 214, 215 }, { 490, 268, 274 }, { 243, 305, 334 },
    { 256, 261, 284 }, { 255, 501, 289 }, { 205, 497, 238 }, { 463, 492, 233 }, { 486, 258, 217 }, { 260, 271, 288 },
    { 147, 520, 160 }, { 257, 269, 295 }, { 262, 498, 282 }, { 259, 494, 281 }, { 495, 476, 293 }, { 303, 254, 232 },
    { 244, 483, 354 }, { 493, 266, 287 }, { 250, 273, 275 }, { 207, 285, 500 }, { 302, 512, 502 }, { 323, 499, 236 },
    { 508, 318, 270 }, { 300, 304, 296 }, { 277, 286, 349 }, { 505, 265, 333 }, { 247, 325, 523 }, { 220, 526, 503 },
    { 301, 513, 355 }, { 518, 292, 356 }, { 504, 344, 350 }, { 506, 510, 353 }, { 306, 337, 280 }, { 509, 516, 336 },
    { 309, 324, 345 }, { 507, 317, 521 }, { 308, 522, 347 }, { 310, 315, 357 }, { 487, 514, 319 }, { 307, 346, 524 },
    { 313, 231, 527 }, { 316, 320, 342 }, { 314, 525, 291 }, { 311, 312, 348 }, { 322, 335, 341 }, { 515, 519, 330 },
    { 321, 340, 352 }, { 517, 328, 298 }, { 326, 267, 343 }, { 272, 351, 358 }, { 511, 329, 331 }, { 327, 332, 338 }
};

static int ldpc_check_padded(const uint8_t p1[FTX_LDPC_N + 1])
{
    int errors = 0;
    for (int m = 0; m < FTX_LDPC_M; ++m)
    {
        const uint8_t* row = kFTX_LDPC_Nm[m];
        uint8_t x = p1[row[0]] ^ p1[row[1]] ^ p1[row[2]] ^ p1[row[3]] ^ p1[row[4]] ^ p1[row[5]] ^ p1[row[6]];
        errors += x;
    }
    return errors;
}

static inline float fast_tanh_vec(float x)
{
    float x2 = x * x;
    float a = x * (945.0f + x2 * (105.0f + x2));
    float b = 945.0f + x2 * (420.0f + x2 * 15.0f);
    float y = a / b;
    uint32_t lt = (uint32_t)(x < -4.97f);
    uint32_t gt = (uint32_t)(x > 4.97f);
    uint32_t in = 1u - (lt | gt);
    float m1 = -1.0f;
    float p1 = 1.0f;
    uint32_t yb, m1b, p1b;
    memcpy(&yb, &y, sizeof(yb));
    memcpy(&m1b, &m1, sizeof(m1b));
    memcpy(&p1b, &p1, sizeof(p1b));
    uint32_t rb = (yb & (0u - in)) | (m1b & (0u - lt)) | (p1b & (0u - gt));
    float res;
    memcpy(&res, &rb, sizeof(res));
    return res;
}

// codeword is 174 log-likelihoods.
// plain is a return value, 174 ints, to be 0 or 1.
// max_iters is how hard to try.
// ok == 87 means success.
void ldpc_decode(float codeword[], int max_iters, uint8_t plain[], int* ok)
{
    float m[FTX_LDPC_M][FTX_LDPC_N]; // ~60 kB
    float e[FTX_LDPC_M][FTX_LDPC_N]; // ~60 kB
    int min_errors = FTX_LDPC_M;

    for (int j = 0; j < FTX_LDPC_M; j++)
    {
        for (int i = 0; i < FTX_LDPC_N; i++)
        {
            m[j][i] = codeword[i];
            e[j][i] = 0.0f;
        }
    }

    for (int iter = 0; iter < max_iters; iter++)
    {
        for (int j = 0; j < FTX_LDPC_M; j++)
        {
            for (int ii1 = 0; ii1 < kFTX_LDPC_Num_rows[j]; ii1++)
            {
                int i1 = kFTX_LDPC_Nm[j][ii1] - 1;
                float a = 1.0f;
                for (int ii2 = 0; ii2 < kFTX_LDPC_Num_rows[j]; ii2++)
                {
                    int i2 = kFTX_LDPC_Nm[j][ii2] - 1;
                    if (i2 != i1)
                    {
                        a *= fast_tanh(-m[j][i2] / 2.0f);
                    }
                }
                e[j][i1] = -2.0f * fast_atanh(a);
            }
        }

        for (int i = 0; i < FTX_LDPC_N; i++)
        {
            float l = codeword[i];
            for (int j = 0; j < 3; j++)
                l += e[kFTX_LDPC_Mn[i][j] - 1][i];
            plain[i] = (l > 0) ? 1 : 0;
        }

        int errors = ldpc_check(plain);

        if (errors < min_errors)
        {
            // Update the current best result
            min_errors = errors;

            if (errors == 0)
            {
                break; // Found a perfect answer
            }
        }

        for (int i = 0; i < FTX_LDPC_N; i++)
        {
            for (int ji1 = 0; ji1 < 3; ji1++)
            {
                int j1 = kFTX_LDPC_Mn[i][ji1] - 1;
                float l = codeword[i];
                for (int ji2 = 0; ji2 < 3; ji2++)
                {
                    if (ji1 != ji2)
                    {
                        int j2 = kFTX_LDPC_Mn[i][ji2] - 1;
                        l += e[j2][i];
                    }
                }
                m[j1][i] = l;
            }
        }
    }

    *ok = min_errors;
}

//
// does a 174-bit codeword pass the FT8's LDPC parity checks?
// returns the number of parity errors.
// 0 means total success.
//
static int ldpc_check(uint8_t codeword[])
{
    int errors = 0;

    for (int m = 0; m < FTX_LDPC_M; ++m)
    {
        uint8_t x = 0;
        for (int i = 0; i < kFTX_LDPC_Num_rows[m]; ++i)
        {
            x ^= codeword[kFTX_LDPC_Nm[m][i] - 1];
        }
        if (x != 0)
        {
            ++errors;
        }
    }
    return errors;
}

void bp_decode(float codeword[], int max_iters, uint8_t plain[], int* ok)
{
    float tov[3][FTX_LDPC_N];
    float edge[LDPC_EDGE_BUF_LEN];
    uint8_t p1[FTX_LDPC_N + 1];
    p1[0] = 0;

    int min_errors = FTX_LDPC_M;

    // Initialize variable-to-check and padding lanes
    memset(tov, 0, sizeof(tov));
    for (int k = 0; k < 6; ++k)
    {
        for (int c = LDPC_NUM_DEG6_CHECKS; c < LDPC_DEG6_STRIDE; ++c)
        {
            edge[k * LDPC_DEG6_STRIDE + c] = 0.0f;
        }
    }

    for (int iter = 0; iter < max_iters; ++iter)
    {
        // Hard decision guess (tov=0 in iter 0)
        int plain_sum = 0;
        for (int n = 0; n < FTX_LDPC_N; ++n)
        {
            uint8_t bit = (((codeword[n] + tov[0][n]) + tov[1][n]) + tov[2][n] > 0.0f) ? 1u : 0u;
            plain[n] = bit;
            p1[n + 1] = bit;
            plain_sum += bit;
        }

        if (plain_sum == 0)
        {
            // message converged to all-zeros, which is prohibited
            break;
        }

        // Check to see if we have a codeword (check before we do any iter)
        int errors = ldpc_check_padded(p1);

        if (errors < min_errors)
        {
            // we have a better guess - update the result
            min_errors = errors;

            if (errors == 0)
            {
                break; // Found a perfect answer
            }
        }

        // Send messages from variable nodes to check nodes (exact left-to-right sum order)
        for (int n = 0; n < FTX_LDPC_N; ++n)
        {
            float cw = codeword[n];
            float v0 = tov[0][n];
            float v1 = tov[1][n];
            float v2 = tov[2][n];
            float s0 = cw + v0;
            edge[kLDPC_var_edge[n][0]] = -0.5f * ((cw + v1) + v2);
            edge[kLDPC_var_edge[n][1]] = -0.5f * (s0 + v2);
            edge[kLDPC_var_edge[n][2]] = -0.5f * (s0 + v1);
        }

        for (int e = 0; e < LDPC_EDGE_BUF_LEN; ++e)
        {
            edge[e] = fast_tanh_vec(edge[e]);
        }

        // Check-to-variable leave-one-out products with left-to-right prefix reuse
        // (preserves exact left-to-right IEEE-754 multiplication order)
        float* c6_0 = edge + 0 * LDPC_DEG6_STRIDE;
        float* c6_1 = edge + 1 * LDPC_DEG6_STRIDE;
        float* c6_2 = edge + 2 * LDPC_DEG6_STRIDE;
        float* c6_3 = edge + 3 * LDPC_DEG6_STRIDE;
        float* c6_4 = edge + 4 * LDPC_DEG6_STRIDE;
        float* c6_5 = edge + 5 * LDPC_DEG6_STRIDE;
        for (int c = 0; c < LDPC_DEG6_STRIDE; ++c)
        {
            float t0 = c6_0[c];
            float t1 = c6_1[c];
            float t2 = c6_2[c];
            float t3 = c6_3[c];
            float t4 = c6_4[c];
            float t5 = c6_5[c];
            float p1v = 1.0f * t0;
            float p2v = p1v * t1;
            float p3v = p2v * t2;
            float p4v = p3v * t3;
            c6_5[c] = p4v * t4;
            c6_4[c] = p4v * t5;
            c6_3[c] = (p3v * t4) * t5;
            c6_2[c] = ((p2v * t3) * t4) * t5;
            c6_1[c] = (((p1v * t2) * t3) * t4) * t5;
            c6_0[c] = ((((1.0f * t1) * t2) * t3) * t4) * t5;
        }

        float* c7_0 = edge + LDPC_DEG7_OFFSET + 0 * LDPC_NUM_DEG7_CHECKS;
        float* c7_1 = edge + LDPC_DEG7_OFFSET + 1 * LDPC_NUM_DEG7_CHECKS;
        float* c7_2 = edge + LDPC_DEG7_OFFSET + 2 * LDPC_NUM_DEG7_CHECKS;
        float* c7_3 = edge + LDPC_DEG7_OFFSET + 3 * LDPC_NUM_DEG7_CHECKS;
        float* c7_4 = edge + LDPC_DEG7_OFFSET + 4 * LDPC_NUM_DEG7_CHECKS;
        float* c7_5 = edge + LDPC_DEG7_OFFSET + 5 * LDPC_NUM_DEG7_CHECKS;
        float* c7_6 = edge + LDPC_DEG7_OFFSET + 6 * LDPC_NUM_DEG7_CHECKS;
        for (int c = 0; c < LDPC_NUM_DEG7_CHECKS; ++c)
        {
            float t0 = c7_0[c];
            float t1 = c7_1[c];
            float t2 = c7_2[c];
            float t3 = c7_3[c];
            float t4 = c7_4[c];
            float t5 = c7_5[c];
            float t6 = c7_6[c];
            float p1v = 1.0f * t0;
            float p2v = p1v * t1;
            float p3v = p2v * t2;
            float p4v = p3v * t3;
            float p5v = p4v * t4;
            c7_6[c] = p5v * t5;
            c7_5[c] = p5v * t6;
            c7_4[c] = (p4v * t5) * t6;
            c7_3[c] = ((p3v * t4) * t5) * t6;
            c7_2[c] = (((p2v * t3) * t4) * t5) * t6;
            c7_1[c] = ((((p1v * t2) * t3) * t4) * t5) * t6;
            c7_0[c] = (((((1.0f * t1) * t2) * t3) * t4) * t5) * t6;
        }

        for (int e = 0; e < LDPC_EDGE_BUF_LEN; ++e)
        {
            edge[e] = -2.0f * fast_atanh(edge[e]);
        }

        for (int n = 0; n < FTX_LDPC_N; ++n)
        {
            tov[0][n] = edge[kLDPC_var_edge[n][0]];
            tov[1][n] = edge[kLDPC_var_edge[n][1]];
            tov[2][n] = edge[kLDPC_var_edge[n][2]];
        }
    }

    *ok = min_errors;
}

// Ideas for approximating tanh/atanh:
// * https://varietyofsound.wordpress.com/2011/02/14/efficient-tanh-computation-using-lamberts-continued-fraction/
// * http://functions.wolfram.com/ElementaryFunctions/ArcTanh/10/0001/
// * https://mathr.co.uk/blog/2017-09-06_approximating_hyperbolic_tangent.html
// * https://math.stackexchange.com/a/446411

static float fast_tanh(float x)
{
    if (x < -4.97f)
    {
        return -1.0f;
    }
    if (x > 4.97f)
    {
        return 1.0f;
    }
    float x2 = x * x;
    // float a = x * (135135.0f + x2 * (17325.0f + x2 * (378.0f + x2)));
    // float b = 135135.0f + x2 * (62370.0f + x2 * (3150.0f + x2 * 28.0f));
    // float a = x * (10395.0f + x2 * (1260.0f + x2 * 21.0f));
    // float b = 10395.0f + x2 * (4725.0f + x2 * (210.0f + x2));
    float a = x * (945.0f + x2 * (105.0f + x2));
    float b = 945.0f + x2 * (420.0f + x2 * 15.0f);
    return a / b;
}

static float fast_atanh(float x)
{
    float x2 = x * x;
    // float a = x * (-15015.0f + x2 * (19250.0f + x2 * (-5943.0f + x2 * 256.0f)));
    // float b = (-15015.0f + x2 * (24255.0f + x2 * (-11025.0f + x2 * 1225.0f)));
    // float a = x * (-1155.0f + x2 * (1190.0f + x2 * -231.0f));
    // float b = (-1155.0f + x2 * (1575.0f + x2 * (-525.0f + x2 * 25.0f)));
    float a = x * (945.0f + x2 * (-735.0f + x2 * 64.0f));
    float b = (945.0f + x2 * (-1050.0f + x2 * 225.0f));
    return a / b;
}
