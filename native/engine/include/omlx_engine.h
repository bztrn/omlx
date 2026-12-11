/* SPDX-License-Identifier: Apache-2.0 */
/*
 * C ABI between the Rust control plane and the C++ MLX engine.
 *
 * Rules that hold for every declaration in this file:
 *  - Handles are opaque. No C++ type crosses the boundary.
 *  - Every function returns omlx_status unless stated otherwise. No exception
 *    crosses. On failure, omlx_last_error() describes the cause.
 *  - Every struct starts with uint32_t struct_size. The caller sets it to
 *    sizeof(the struct) before the call; a smaller value is OMLX_E_INVALID.
 *  - The thread that calls omlx_engine_load() is the engine thread of that
 *    engine. Every function that takes an omlx_engine* or an omlx_seq* must
 *    run on it and returns OMLX_E_WRONG_THREAD otherwise. Runtime and payload
 *    functions may run on any thread.
 *  - The caller owns its inputs; the engine copies what it keeps.
 */
#ifndef OMLX_ENGINE_H
#define OMLX_ENGINE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define OMLX_ENGINE_ABI_VERSION 0u

typedef int32_t omlx_status;
enum {
  OMLX_OK = 0,
  OMLX_UNSUPPORTED = 1,
  OMLX_E_OOM = 2,
  OMLX_E_CACHE_CORRUPT = 3,
  OMLX_E_OVERFLOW = 4,
  OMLX_E_INVALID = 5,
  OMLX_E_WRONG_THREAD = 6,
  OMLX_E_INTERNAL = -1
};

enum {
  OMLX_FINISH_NONE = 0,
  OMLX_FINISH_STOP = 1,
  OMLX_FINISH_LENGTH = 2
};

enum {
  OMLX_DTYPE_FLOAT16 = 1,
  OMLX_DTYPE_BFLOAT16 = 2,
  OMLX_DTYPE_FLOAT32 = 3
};

#define OMLX_MAX_DIMS 8
#define OMLX_CACHE_END UINT32_MAX

typedef struct omlx_engine omlx_engine;
typedef struct omlx_seq omlx_seq;
typedef struct omlx_payload omlx_payload;

typedef struct omlx_rt_config {
  uint32_t struct_size;
  uint32_t reserved;
  uint64_t memory_limit_bytes; /* 0 keeps the current limit */
  uint64_t cache_limit_bytes;  /* 0 keeps the current limit */
} omlx_rt_config;

typedef struct omlx_memory_stats {
  uint32_t struct_size;
  uint32_t reserved;
  uint64_t active_bytes;
  uint64_t cache_bytes;
  uint64_t peak_bytes;
} omlx_memory_stats;

typedef struct omlx_load_params {
  uint32_t struct_size;
  uint32_t reserved;
  const char* model_dir; /* holds config.json and *.safetensors */
} omlx_load_params;

typedef struct omlx_engine_info {
  uint32_t struct_size;
  uint32_t vocab_size;
  uint32_t num_layers;
  uint32_t hidden_size;
  uint32_t num_kv_heads;
  uint32_t head_dim;
  uint32_t kv_dtype;           /* OMLX_DTYPE_* of cache tensors */
  uint32_t reserved;
  uint64_t kv_bytes_per_token; /* keys and values of all layers */
} omlx_engine_info;

typedef struct omlx_seq_params {
  uint32_t struct_size;
  uint32_t max_tokens;        /* > 0; the row finishes with LENGTH at this count */
  float temperature;          /* 0 selects argmax */
  uint32_t reserved;
  uint64_t seed;              /* starts the row's key chain when temperature > 0 */
  const uint32_t* stop_tokens; /* the row finishes with STOP on any of these */
  size_t n_stop_tokens;
} omlx_seq_params;

typedef struct omlx_prefill_result {
  uint32_t struct_size;
  uint32_t cache_tokens; /* tokens held by the sequence cache after the call */
} omlx_prefill_result;

typedef struct omlx_token_event {
  uint32_t struct_size;
  uint32_t token;
  uint64_t uid;
  uint32_t finish;       /* OMLX_FINISH_* */
  uint32_t cache_tokens; /* tokens held by the row's cache, this token included */
  const float* logprobs; /* vocab_size values; valid until the next omlx_decode_step */
} omlx_token_event;

typedef struct omlx_tensor_view {
  uint32_t struct_size;
  uint32_t dtype; /* OMLX_DTYPE_* */
  uint32_t ndim;
  uint32_t reserved;
  uint64_t shape[OMLX_MAX_DIMS];
  const void* data;
  size_t nbytes;
  const char* name; /* "layers.<i>.keys" or "layers.<i>.values" */
} omlx_tensor_view;

typedef struct omlx_cache_block {
  uint32_t struct_size;
  uint32_t reserved;
  const omlx_tensor_view* views;
  size_t n_views;
} omlx_cache_block;

/* Any thread. */
uint32_t omlx_abi_version(void);
/* Message of the last failed call on the calling thread; "" after a success. */
const char* omlx_last_error(void);
omlx_status omlx_rt_init(const omlx_rt_config* cfg);
omlx_status omlx_rt_memory(omlx_memory_stats* out);

/* The calling thread becomes the engine thread. */
omlx_status omlx_engine_load(const omlx_load_params* params, omlx_engine** out);
omlx_status omlx_engine_describe(const omlx_engine* engine, omlx_engine_info* out);
/* Fails with OMLX_E_INVALID while a sequence of the engine is alive. */
omlx_status omlx_engine_free(omlx_engine* engine);

omlx_status omlx_seq_new(omlx_engine* engine, const omlx_seq_params* params, omlx_seq** out);
/* Fails with OMLX_E_INVALID while the sequence is in the decode batch. */
omlx_status omlx_seq_free(omlx_seq* seq);

/*
 * Runs tokens through the model and appends them to the sequence cache.
 * A failed call leaves the cache and its token count as they were.
 */
omlx_status omlx_prefill(omlx_seq* seq, const uint32_t* tokens, size_t n_tokens,
                         omlx_prefill_result* out);

/*
 * Moves the sequence into the decode batch. last_token is run through the
 * model and the first output token is sampled; omlx_decode_step returns it.
 * A failed call leaves the batch and the sequence as they were.
 */
omlx_status omlx_batch_insert(omlx_engine* engine, omlx_seq* seq, uint32_t last_token,
                              uint64_t* uid_out);
/*
 * One decode step for every row: returns the token sampled by the previous
 * call for each row, runs it through the model and samples the next one.
 * A row whose event carries a finish reason has left the batch, with its
 * cache back in its sequence. cap smaller than the batch is OMLX_E_OVERFLOW
 * and leaves the batch untouched; *n_out is then the required capacity.
 * Any other failure also leaves the batch and every sequence as they were,
 * so the step can be retried.
 */
omlx_status omlx_decode_step(omlx_engine* engine, omlx_token_event* out, size_t cap,
                             size_t* n_out);
/*
 * Takes the row out of the batch; its cache goes back to its sequence.
 * A failed call leaves the batch and the sequence as they were.
 */
omlx_status omlx_batch_remove(omlx_engine* engine, uint64_t uid, omlx_seq** detached_out);

/*
 * Copies cache tokens [tok_begin, tok_end) of a detached sequence into host
 * memory. tok_end may be OMLX_CACHE_END. Two views per layer, keys first.
 */
omlx_status omlx_cache_extract(omlx_seq* seq, uint32_t tok_begin, uint32_t tok_end,
                               omlx_payload** out);
/* Any thread. The views stay valid until omlx_payload_release. */
omlx_status omlx_payload_views(const omlx_payload* payload, const omlx_tensor_view** views,
                               size_t* n_views);
/* Any thread. */
void omlx_payload_release(omlx_payload* payload);
/*
 * Fills the empty cache of a detached sequence from blocks that cover
 * consecutive token ranges. A block that does not fit the model is
 * OMLX_E_CACHE_CORRUPT and leaves the sequence empty.
 */
omlx_status omlx_cache_restore(omlx_seq* seq, const omlx_cache_block* blocks, size_t n_blocks);

#ifdef __cplusplus
}
#endif

#endif
