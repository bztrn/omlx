// SPDX-License-Identifier: Apache-2.0
use omlx_engine_sys as sys;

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
}
