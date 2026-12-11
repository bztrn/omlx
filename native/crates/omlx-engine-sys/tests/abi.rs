// SPDX-License-Identifier: Apache-2.0
//! Checks that the declarations agree with the linked C library.

use std::ffi::{CStr, CString};
use std::mem::{offset_of, size_of};
use std::ptr;
use std::thread;

use omlx_engine_sys as sys;

const MODEL_DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/conformance/goldens/unit/engine/model"
);

fn last_error() -> String {
    unsafe { CStr::from_ptr(sys::omlx_last_error()) }
        .to_string_lossy()
        .into_owned()
}

fn load() -> *mut sys::omlx_engine {
    let model_dir = CString::new(MODEL_DIR).unwrap();
    let params = sys::omlx_load_params {
        struct_size: size_of::<sys::omlx_load_params>() as u32,
        reserved: 0,
        model_dir: model_dir.as_ptr(),
    };
    let mut engine = ptr::null_mut();
    let status = unsafe { sys::omlx_engine_load(&params, &mut engine) };
    assert_eq!(status, sys::OMLX_OK, "{}", last_error());
    engine
}

fn empty_info() -> sys::omlx_engine_info {
    sys::omlx_engine_info {
        struct_size: size_of::<sys::omlx_engine_info>() as u32,
        vocab_size: 0,
        num_layers: 0,
        hidden_size: 0,
        num_kv_heads: 0,
        head_dim: 0,
        kv_dtype: 0,
        reserved: 0,
        kv_bytes_per_token: 0,
    }
}

#[test]
fn abi_version_matches_the_header() {
    assert_eq!(
        unsafe { sys::omlx_abi_version() },
        sys::OMLX_ENGINE_ABI_VERSION
    );
    assert_eq!(sys::OMLX_ENGINE_ABI_VERSION, 0);
}

#[test]
fn struct_layouts_match_the_lp64_c_layout() {
    assert_eq!(size_of::<sys::omlx_rt_config>(), 24);
    assert_eq!(size_of::<sys::omlx_memory_stats>(), 32);
    assert_eq!(size_of::<sys::omlx_load_params>(), 16);
    assert_eq!(size_of::<sys::omlx_engine_info>(), 40);
    assert_eq!(size_of::<sys::omlx_seq_params>(), 40);
    assert_eq!(size_of::<sys::omlx_prefill_result>(), 8);
    assert_eq!(size_of::<sys::omlx_token_event>(), 32);
    assert_eq!(size_of::<sys::omlx_tensor_view>(), 104);
    assert_eq!(size_of::<sys::omlx_cache_block>(), 24);
    assert_eq!(offset_of!(sys::omlx_engine_info, kv_bytes_per_token), 32);
    assert_eq!(offset_of!(sys::omlx_seq_params, stop_tokens), 24);
    assert_eq!(offset_of!(sys::omlx_token_event, logprobs), 24);
    assert_eq!(offset_of!(sys::omlx_tensor_view, data), 80);
    assert_eq!(offset_of!(sys::omlx_tensor_view, name), 96);
}

#[test]
fn a_struct_size_that_is_too_small_is_invalid() {
    let mut stats = sys::omlx_memory_stats {
        struct_size: 8,
        reserved: 0,
        active_bytes: 0,
        cache_bytes: 0,
        peak_bytes: 0,
    };
    assert_eq!(
        unsafe { sys::omlx_rt_memory(&mut stats) },
        sys::OMLX_E_INVALID
    );
    assert_eq!(
        last_error(),
        "omlx_memory_stats has a struct_size that is too small"
    );
}

#[test]
fn load_describe_and_free_round_trip() {
    let engine = load();
    let mut info = empty_info();
    assert_eq!(
        unsafe { sys::omlx_engine_describe(engine, &mut info) },
        sys::OMLX_OK
    );
    assert_eq!(
        (
            info.vocab_size,
            info.num_layers,
            info.hidden_size,
            info.num_kv_heads,
            info.head_dim
        ),
        (64, 2, 32, 2, 8)
    );
    assert_eq!(info.kv_dtype, sys::OMLX_DTYPE_FLOAT32);
    assert_eq!(info.kv_bytes_per_token, 256);
    assert_eq!(last_error(), "");
    assert_eq!(unsafe { sys::omlx_engine_free(engine) }, sys::OMLX_OK);
}

#[test]
fn a_call_from_a_foreign_thread_is_wrong_thread() {
    let engine = load();
    let address = engine as usize;
    let foreign = thread::spawn(move || {
        let engine = address as *mut sys::omlx_engine;
        let mut info = empty_info();
        let describe = unsafe { sys::omlx_engine_describe(engine, &mut info) };
        let message = last_error();
        let free = unsafe { sys::omlx_engine_free(engine) };
        (describe, message, free)
    })
    .join()
    .unwrap();
    assert_eq!(
        foreign,
        (
            sys::OMLX_E_WRONG_THREAD,
            "called from a thread that is not the engine thread".to_owned(),
            sys::OMLX_E_WRONG_THREAD
        )
    );
    assert_eq!(unsafe { sys::omlx_engine_free(engine) }, sys::OMLX_OK);
}
