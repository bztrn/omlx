// SPDX-License-Identifier: Apache-2.0
use std::ffi::CStr;
use std::ptr::{self, NonNull};
use std::slice;

use omlx_engine_sys as sys;

use crate::{Error, check};

/// Element type of a cache tensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dtype {
    Float16,
    BFloat16,
    Float32,
}

impl Dtype {
    pub(crate) fn from_code(code: u32) -> Option<Dtype> {
        match code {
            sys::OMLX_DTYPE_FLOAT16 => Some(Dtype::Float16),
            sys::OMLX_DTYPE_BFLOAT16 => Some(Dtype::BFloat16),
            sys::OMLX_DTYPE_FLOAT32 => Some(Dtype::Float32),
            _ => None,
        }
    }

    pub(crate) fn code(self) -> u32 {
        match self {
            Dtype::Float16 => sys::OMLX_DTYPE_FLOAT16,
            Dtype::BFloat16 => sys::OMLX_DTYPE_BFLOAT16,
            Dtype::Float32 => sys::OMLX_DTYPE_FLOAT32,
        }
    }
}

/// One cache tensor in host memory: `layers.<i>.keys` or `layers.<i>.values`,
/// shape `[1, kv_heads, tokens, head_dim]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TensorView<'a> {
    pub name: &'a str,
    pub dtype: Dtype,
    pub shape: Vec<u64>,
    pub data: &'a [u8],
}

/// Host copy of a token range of a sequence cache.
#[derive(Debug)]
pub struct Payload {
    raw: NonNull<sys::omlx_payload>,
}

// SAFETY: a payload owns plain host buffers and the C functions that take one run on any thread.
unsafe impl Send for Payload {}

impl Payload {
    pub(crate) fn from_raw(raw: NonNull<sys::omlx_payload>) -> Payload {
        Payload { raw }
    }

    /// The tensors of the payload: keys then values for each layer.
    pub fn tensors(&self) -> Result<Vec<TensorView<'_>>, Error> {
        let mut views = ptr::null();
        let mut n_views = 0usize;
        // SAFETY: the payload is alive and both out pointers are valid.
        check(unsafe { sys::omlx_payload_views(self.raw.as_ptr(), &mut views, &mut n_views) })?;
        if n_views == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: the payload owns n_views views until it is released, which needs ownership of self.
        let raw = unsafe { slice::from_raw_parts(views, n_views) };
        raw.iter()
            .map(|view| {
                let dtype = Dtype::from_code(view.dtype)
                    .ok_or_else(|| Error::Internal("payload has an unknown dtype".to_owned()))?;
                let shape = view
                    .shape
                    .get(..view.ndim as usize)
                    .ok_or_else(|| Error::Internal("payload has too many dimensions".to_owned()))?
                    .to_vec();
                // SAFETY: name is a NUL-terminated string owned by the payload.
                let name = unsafe { CStr::from_ptr(view.name) }
                    .to_str()
                    .map_err(|_| Error::Internal("payload name is not UTF-8".to_owned()))?;
                // SAFETY: data points at nbytes bytes owned by the payload.
                let data = unsafe { slice::from_raw_parts(view.data.cast::<u8>(), view.nbytes) };
                Ok(TensorView {
                    name,
                    dtype,
                    shape,
                    data,
                })
            })
            .collect()
    }
}

impl Drop for Payload {
    fn drop(&mut self) {
        // SAFETY: the handle came from omlx_cache_extract and is released exactly once.
        unsafe { sys::omlx_payload_release(self.raw.as_ptr()) };
    }
}
