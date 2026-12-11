// SPDX-License-Identifier: Apache-2.0
//! Safe wrapper over the native MLX engine.
//!
//! An [`Engine`] and its [`Sequence`]s belong to the thread that loaded the
//! engine. Both are `!Send`, so safe code cannot make the call that the C
//! library answers with `OMLX_E_WRONG_THREAD`. A [`Payload`] holds host bytes
//! and may move to another thread.

mod engine;
mod payload;

use std::ffi::CStr;

use omlx_engine_sys as sys;

pub use engine::{Engine, EngineInfo, Finish, SeqParams, Sequence, TokenEvent};
pub use payload::{Dtype, Payload, TensorView};

/// End bound for [`Sequence::extract`] that means "every token the cache holds".
pub const CACHE_END: u32 = sys::OMLX_CACHE_END;

/// A failed engine call: the status of `omlx_engine.h` with the message of `omlx_last_error`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("out of memory: {0}")]
    OutOfMemory(String),
    #[error("cache corrupt: {0}")]
    CacheCorrupt(String),
    #[error("overflow: {0}")]
    Overflow(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("wrong thread: {0}")]
    WrongThread(String),
    #[error("internal: {0}")]
    Internal(String),
}

/// Limits for the MLX allocator. A zero keeps the current limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeConfig {
    pub memory_limit_bytes: u64,
    pub cache_limit_bytes: u64,
}

/// Allocator counters of the MLX runtime in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryStats {
    pub active_bytes: u64,
    pub cache_bytes: u64,
    pub peak_bytes: u64,
}

/// ABI version of the linked engine library.
pub fn abi_version() -> u32 {
    // SAFETY: the function takes no arguments and reads a constant.
    unsafe { sys::omlx_abi_version() }
}

/// Applies allocator limits to the MLX runtime.
pub fn init_runtime(config: RuntimeConfig) -> Result<(), Error> {
    let raw = sys::omlx_rt_config {
        struct_size: struct_size::<sys::omlx_rt_config>(),
        reserved: 0,
        memory_limit_bytes: config.memory_limit_bytes,
        cache_limit_bytes: config.cache_limit_bytes,
    };
    // SAFETY: raw is a valid omlx_rt_config for the duration of the call.
    check(unsafe { sys::omlx_rt_init(&raw) })
}

/// Reads the allocator counters of the MLX runtime.
pub fn memory_stats() -> Result<MemoryStats, Error> {
    let mut raw = sys::omlx_memory_stats {
        struct_size: struct_size::<sys::omlx_memory_stats>(),
        reserved: 0,
        active_bytes: 0,
        cache_bytes: 0,
        peak_bytes: 0,
    };
    // SAFETY: raw is a valid omlx_memory_stats that the call fills in.
    check(unsafe { sys::omlx_rt_memory(&mut raw) })?;
    Ok(MemoryStats {
        active_bytes: raw.active_bytes,
        cache_bytes: raw.cache_bytes,
        peak_bytes: raw.peak_bytes,
    })
}

pub(crate) fn struct_size<T>() -> u32 {
    size_of::<T>() as u32
}

pub(crate) fn check(status: sys::omlx_status) -> Result<(), Error> {
    if status == sys::OMLX_OK {
        return Ok(());
    }
    // SAFETY: omlx_last_error returns a NUL-terminated string that this thread owns
    // until its next engine call.
    let message = unsafe { CStr::from_ptr(sys::omlx_last_error()) }
        .to_string_lossy()
        .into_owned();
    Err(match status {
        sys::OMLX_UNSUPPORTED => Error::Unsupported(message),
        sys::OMLX_E_OOM => Error::OutOfMemory(message),
        sys::OMLX_E_CACHE_CORRUPT => Error::CacheCorrupt(message),
        sys::OMLX_E_OVERFLOW => Error::Overflow(message),
        sys::OMLX_E_INVALID => Error::Invalid(message),
        sys::OMLX_E_WRONG_THREAD => Error::WrongThread(message),
        _ => Error::Internal(message),
    })
}

trait AmbiguousIfSend<A> {
    fn probe() {}
}
impl<T: ?Sized> AmbiguousIfSend<()> for T {}
impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

// Fails to compile if a handle becomes Send: the probe would then have two candidates.
const _: fn() = || {
    let _ = <Engine as AmbiguousIfSend<_>>::probe;
    let _ = <Sequence as AmbiguousIfSend<_>>::probe;
};

const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<Payload>();
    assert_send::<Error>();
};
