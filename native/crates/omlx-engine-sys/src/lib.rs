// SPDX-License-Identifier: Apache-2.0
//! Raw bindings to omlx_engine.h.
//!
//! The declarations mirror `native/engine/include/omlx_engine.h` field for
//! field. The build script exports the directory of `libmlx` to dependent
//! build scripts as `DEP_OMLX_ENGINE_MLX_LIB_DIR`.

#![allow(non_camel_case_types)]

use libc::{c_char, c_void, size_t};

pub const OMLX_ENGINE_ABI_VERSION: u32 = 0;

pub type omlx_status = i32;
pub const OMLX_OK: omlx_status = 0;
pub const OMLX_UNSUPPORTED: omlx_status = 1;
pub const OMLX_E_OOM: omlx_status = 2;
pub const OMLX_E_CACHE_CORRUPT: omlx_status = 3;
pub const OMLX_E_OVERFLOW: omlx_status = 4;
pub const OMLX_E_INVALID: omlx_status = 5;
pub const OMLX_E_WRONG_THREAD: omlx_status = 6;
pub const OMLX_E_INTERNAL: omlx_status = -1;

pub const OMLX_FINISH_NONE: u32 = 0;
pub const OMLX_FINISH_STOP: u32 = 1;
pub const OMLX_FINISH_LENGTH: u32 = 2;

pub const OMLX_DTYPE_FLOAT16: u32 = 1;
pub const OMLX_DTYPE_BFLOAT16: u32 = 2;
pub const OMLX_DTYPE_FLOAT32: u32 = 3;

pub const OMLX_MAX_DIMS: usize = 8;
pub const OMLX_CACHE_END: u32 = u32::MAX;

#[repr(C)]
pub struct omlx_engine {
    _opaque: [u8; 0],
}

#[repr(C)]
pub struct omlx_seq {
    _opaque: [u8; 0],
}

#[repr(C)]
pub struct omlx_payload {
    _opaque: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_rt_config {
    pub struct_size: u32,
    pub reserved: u32,
    pub memory_limit_bytes: u64,
    pub cache_limit_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_memory_stats {
    pub struct_size: u32,
    pub reserved: u32,
    pub active_bytes: u64,
    pub cache_bytes: u64,
    pub peak_bytes: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_load_params {
    pub struct_size: u32,
    pub reserved: u32,
    pub model_dir: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_engine_info {
    pub struct_size: u32,
    pub vocab_size: u32,
    pub num_layers: u32,
    pub hidden_size: u32,
    pub num_kv_heads: u32,
    pub head_dim: u32,
    pub kv_dtype: u32,
    pub reserved: u32,
    pub kv_bytes_per_token: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_seq_params {
    pub struct_size: u32,
    pub max_tokens: u32,
    pub temperature: f32,
    pub reserved: u32,
    pub seed: u64,
    pub stop_tokens: *const u32,
    pub n_stop_tokens: size_t,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_prefill_result {
    pub struct_size: u32,
    pub cache_tokens: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_token_event {
    pub struct_size: u32,
    pub token: u32,
    pub uid: u64,
    pub finish: u32,
    pub cache_tokens: u32,
    pub logprobs: *const f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_tensor_view {
    pub struct_size: u32,
    pub dtype: u32,
    pub ndim: u32,
    pub reserved: u32,
    pub shape: [u64; OMLX_MAX_DIMS],
    pub data: *const c_void,
    pub nbytes: size_t,
    pub name: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct omlx_cache_block {
    pub struct_size: u32,
    pub reserved: u32,
    pub views: *const omlx_tensor_view,
    pub n_views: size_t,
}

unsafe extern "C" {
    pub fn omlx_abi_version() -> u32;
    pub fn omlx_last_error() -> *const c_char;
    pub fn omlx_rt_init(cfg: *const omlx_rt_config) -> omlx_status;
    pub fn omlx_rt_memory(out: *mut omlx_memory_stats) -> omlx_status;

    pub fn omlx_engine_load(
        params: *const omlx_load_params,
        out: *mut *mut omlx_engine,
    ) -> omlx_status;
    pub fn omlx_engine_describe(
        engine: *const omlx_engine,
        out: *mut omlx_engine_info,
    ) -> omlx_status;
    pub fn omlx_engine_free(engine: *mut omlx_engine) -> omlx_status;

    pub fn omlx_seq_new(
        engine: *mut omlx_engine,
        params: *const omlx_seq_params,
        out: *mut *mut omlx_seq,
    ) -> omlx_status;
    pub fn omlx_seq_free(seq: *mut omlx_seq) -> omlx_status;

    pub fn omlx_prefill(
        seq: *mut omlx_seq,
        tokens: *const u32,
        n_tokens: size_t,
        out: *mut omlx_prefill_result,
    ) -> omlx_status;
    pub fn omlx_batch_insert(
        engine: *mut omlx_engine,
        seq: *mut omlx_seq,
        last_token: u32,
        uid_out: *mut u64,
    ) -> omlx_status;
    pub fn omlx_decode_step(
        engine: *mut omlx_engine,
        out: *mut omlx_token_event,
        cap: size_t,
        n_out: *mut size_t,
    ) -> omlx_status;
    pub fn omlx_batch_remove(
        engine: *mut omlx_engine,
        uid: u64,
        detached_out: *mut *mut omlx_seq,
    ) -> omlx_status;

    pub fn omlx_cache_extract(
        seq: *mut omlx_seq,
        tok_begin: u32,
        tok_end: u32,
        out: *mut *mut omlx_payload,
    ) -> omlx_status;
    pub fn omlx_payload_views(
        payload: *const omlx_payload,
        views: *mut *const omlx_tensor_view,
        n_views: *mut size_t,
    ) -> omlx_status;
    pub fn omlx_payload_release(payload: *mut omlx_payload);
    pub fn omlx_cache_restore(
        seq: *mut omlx_seq,
        blocks: *const omlx_cache_block,
        n_blocks: size_t,
    ) -> omlx_status;
}
