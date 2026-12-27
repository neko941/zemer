/* C interface to Zemer. See crates/ffi/src/lib.rs for each function's contract.
 *
 * Audio is double, one channel after another: sample i of channel c is at
 * c * frames + i. A filter section is six numbers: b0 b1 b2 a0 a1 a2.
 * Functions return 0, or a negative error described by zemer_last_error().
 * Paths are UTF-8 on every system. */
#ifndef ZEMER_H
#define ZEMER_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define ZEMER_ABI_VERSION 1

typedef struct {
    double *samples;
    size_t channels;
    size_t frames;
    uint32_t sample_rate;
} ZemerAudio;

typedef struct {
    uint8_t *data;
    size_t length;
} ZemerBytes;

uint32_t zemer_abi_version(void);
const char *zemer_last_error(void);

/* kind: 0 low-pass, 1 high-pass (both at low), 2 band-pass (low to high) */
int32_t zemer_butterworth(uint32_t kind, size_t order, double low, double high, double sample_rate,
                          double *sections, size_t capacity, size_t *count);
int32_t zemer_filter(double *samples, size_t channels, size_t frames, const double *sections, size_t section_count);
int32_t zemer_filter_zero_phase(double *samples, size_t channels, size_t frames, const double *sections,
                                size_t section_count);
int32_t zemer_frequency_response(const double *sections, size_t section_count, const double *frequencies,
                                 size_t count, double sample_rate, double *real_imaginary_pairs);
int32_t zemer_convolve(const double *signal, size_t signal_length, const double *impulse, size_t impulse_length,
                       double *result, size_t length);
/* length: ceil(frames * up / down) */
int32_t zemer_resample(const double *samples, size_t frames, uint32_t up, uint32_t down, double *result,
                       size_t length);

int32_t zemer_loudness(const double *samples, size_t channels, size_t frames, uint32_t sample_rate, double *lufs);
int32_t zemer_true_peak(const double *samples, size_t channels, size_t frames, double *dbtp);

int32_t zemer_read_wav(const char *path_utf8, ZemerAudio *result);
void zemer_free_audio(ZemerAudio *audio);
/* bits: 16, 24 or 32 for integers, -32 or -64 for float; replaces an existing file */
int32_t zemer_write_wav(const char *path_utf8, const double *samples, size_t channels, size_t frames,
                        uint32_t sample_rate, int32_t bits);

int32_t zemer_midi_decode(const uint8_t *file, size_t length, ZemerBytes *events);
int32_t zemer_midi_encode(const uint8_t *events, size_t length, ZemerBytes *file);
void zemer_free_bytes(ZemerBytes *bytes);

#ifdef __cplusplus
}
#endif

#endif
