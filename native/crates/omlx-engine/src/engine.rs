// SPDX-License-Identifier: Apache-2.0
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::CString;
use std::ops::Range;
use std::path::Path;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::slice;

use omlx_engine_sys as sys;

use crate::payload::{Dtype, Payload, TensorView};
use crate::{Error, check, struct_size};

/// Shape of the loaded model as the cache store needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineInfo {
    pub vocab_size: u32,
    pub num_layers: u32,
    pub hidden_size: u32,
    pub num_kv_heads: u32,
    pub head_dim: u32,
    pub kv_dtype: Dtype,
    pub kv_bytes_per_token: u64,
}

/// Sampling and stopping parameters of one sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct SeqParams {
    /// The row finishes with [`Finish::Length`] at this count. Must be greater than 0.
    pub max_tokens: u32,
    /// 0 selects argmax.
    pub temperature: f32,
    /// Starts the key chain of the row when `temperature` is greater than 0.
    pub seed: u64,
    /// The row finishes with [`Finish::Stop`] on any of these tokens.
    pub stop_tokens: Vec<u32>,
}

/// Why a row left the decode batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Stop,
    Length,
}

/// One token of one row. `logprobs` borrows engine memory, so the events of a
/// step must be dropped before the next call that changes the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenEvent<'a> {
    pub uid: u64,
    pub token: u32,
    pub finish: Option<Finish>,
    /// Tokens held by the cache of the row, this token included.
    pub cache_tokens: u32,
    pub logprobs: &'a [f32],
}

struct Handle {
    raw: NonNull<sys::omlx_engine>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: every sequence holds an Rc of this handle, so none is alive here,
        // and Rc keeps the drop on the engine thread.
        unsafe { sys::omlx_engine_free(self.raw.as_ptr()) };
    }
}

struct Row {
    sequence: Sequence,
    decoding: bool,
}

/// A loaded model with its decode batch. Lives on the thread that loaded it.
pub struct Engine {
    rows: HashMap<u64, Row>,
    events: Vec<sys::omlx_token_event>,
    info: EngineInfo,
    handle: Rc<Handle>,
}

impl Engine {
    /// Loads `config.json` and `model*.safetensors` from `model_dir`. The
    /// calling thread becomes the engine thread.
    pub fn load(model_dir: &Path) -> Result<Engine, Error> {
        let dir = CString::new(model_dir.as_os_str().as_encoded_bytes())
            .map_err(|_| Error::Invalid("model_dir contains a NUL byte".to_owned()))?;
        let params = sys::omlx_load_params {
            struct_size: struct_size::<sys::omlx_load_params>(),
            reserved: 0,
            model_dir: dir.as_ptr(),
        };
        let mut raw = ptr::null_mut();
        // SAFETY: params and the out pointer are valid for the call.
        check(unsafe { sys::omlx_engine_load(&params, &mut raw) })?;
        let raw =
            NonNull::new(raw).ok_or_else(|| Error::Internal("engine handle is null".to_owned()))?;
        let handle = Rc::new(Handle { raw });

        let mut described = sys::omlx_engine_info {
            struct_size: struct_size::<sys::omlx_engine_info>(),
            vocab_size: 0,
            num_layers: 0,
            hidden_size: 0,
            num_kv_heads: 0,
            head_dim: 0,
            kv_dtype: 0,
            reserved: 0,
            kv_bytes_per_token: 0,
        };
        // SAFETY: the handle is alive and described is a valid out struct.
        check(unsafe { sys::omlx_engine_describe(handle.raw.as_ptr(), &mut described) })?;
        let kv_dtype = Dtype::from_code(described.kv_dtype)
            .ok_or_else(|| Error::Internal("engine reported an unknown dtype".to_owned()))?;
        Ok(Engine {
            rows: HashMap::new(),
            events: Vec::new(),
            info: EngineInfo {
                vocab_size: described.vocab_size,
                num_layers: described.num_layers,
                hidden_size: described.hidden_size,
                num_kv_heads: described.num_kv_heads,
                head_dim: described.head_dim,
                kv_dtype,
                kv_bytes_per_token: described.kv_bytes_per_token,
            },
            handle,
        })
    }

    pub fn info(&self) -> EngineInfo {
        self.info
    }

    /// Number of rows that the next [`Engine::decode_step`] advances.
    pub fn batch_len(&self) -> usize {
        self.rows.values().filter(|row| row.decoding).count()
    }

    /// Creates a detached sequence with an empty cache.
    pub fn new_sequence(&self, params: &SeqParams) -> Result<Sequence, Error> {
        let raw_params = sys::omlx_seq_params {
            struct_size: struct_size::<sys::omlx_seq_params>(),
            max_tokens: params.max_tokens,
            temperature: params.temperature,
            reserved: 0,
            seed: params.seed,
            stop_tokens: params.stop_tokens.as_ptr(),
            n_stop_tokens: params.stop_tokens.len(),
        };
        let mut raw = ptr::null_mut();
        // SAFETY: the handle is alive; the engine copies the stop tokens before returning.
        check(unsafe { sys::omlx_seq_new(self.handle.raw.as_ptr(), &raw_params, &mut raw) })?;
        let raw = NonNull::new(raw)
            .ok_or_else(|| Error::Internal("sequence handle is null".to_owned()))?;
        Ok(Sequence {
            raw,
            _engine: Rc::clone(&self.handle),
        })
    }

    /// Moves the sequence into the decode batch and returns its uid. The engine
    /// runs `last_token` and samples the first output token, which the next
    /// [`Engine::decode_step`] returns. On failure the sequence is dropped.
    pub fn insert(&mut self, sequence: Sequence, last_token: u32) -> Result<u64, Error> {
        let mut uid = 0u64;
        // SAFETY: both handles are alive and the out pointer is valid.
        check(unsafe {
            sys::omlx_batch_insert(
                self.handle.raw.as_ptr(),
                sequence.raw.as_ptr(),
                last_token,
                &mut uid,
            )
        })?;
        self.rows.insert(
            uid,
            Row {
                sequence,
                decoding: true,
            },
        );
        Ok(uid)
    }

    /// One decode step for every row. A row whose event carries a finish
    /// reason has left the batch; [`Engine::remove`] hands its sequence back.
    /// A failed step leaves the batch and every row as they were.
    pub fn decode_step(&mut self) -> Result<Vec<TokenEvent<'_>>, Error> {
        let cap = self.batch_len();
        self.events.clear();
        self.events.resize(
            cap,
            sys::omlx_token_event {
                struct_size: struct_size::<sys::omlx_token_event>(),
                token: 0,
                uid: 0,
                finish: sys::OMLX_FINISH_NONE,
                cache_tokens: 0,
                logprobs: ptr::null(),
            },
        );
        let mut n_events = 0usize;
        // SAFETY: the buffer holds cap events and the out pointer is valid.
        check(unsafe {
            sys::omlx_decode_step(
                self.handle.raw.as_ptr(),
                self.events.as_mut_ptr(),
                cap,
                &mut n_events,
            )
        })?;
        self.events.truncate(n_events);

        let vocab = self.info.vocab_size as usize;
        let mut out = Vec::with_capacity(n_events);
        for event in &self.events {
            let finish = match event.finish {
                sys::OMLX_FINISH_NONE => None,
                sys::OMLX_FINISH_STOP => Some(Finish::Stop),
                sys::OMLX_FINISH_LENGTH => Some(Finish::Length),
                _ => {
                    return Err(Error::Internal(
                        "engine reported an unknown finish reason".to_owned(),
                    ));
                }
            };
            if finish.is_some()
                && let Some(row) = self.rows.get_mut(&event.uid)
            {
                row.decoding = false;
            }
            // SAFETY: the engine keeps vocab_size floats alive until the next decode
            // step, and that call needs the &mut self that the result borrows.
            let logprobs = unsafe { slice::from_raw_parts(event.logprobs, vocab) };
            out.push(TokenEvent {
                uid: event.uid,
                token: event.token,
                finish,
                cache_tokens: event.cache_tokens,
                logprobs,
            });
        }
        Ok(out)
    }

    /// Hands back the sequence of `uid` with its cache. A row that is still
    /// decoding is taken out of the batch first.
    pub fn remove(&mut self, uid: u64) -> Result<Sequence, Error> {
        match self.rows.entry(uid) {
            Entry::Vacant(_) => Err(Error::Invalid("uid is not held by this engine".to_owned())),
            Entry::Occupied(entry) => {
                if entry.get().decoding {
                    let mut detached = ptr::null_mut();
                    // SAFETY: the handle is alive and the out pointer is valid.
                    check(unsafe {
                        sys::omlx_batch_remove(self.handle.raw.as_ptr(), uid, &mut detached)
                    })?;
                }
                Ok(entry.remove().sequence)
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        for (uid, row) in &self.rows {
            if row.decoding {
                let mut detached = ptr::null_mut();
                // SAFETY: the handle is alive; a row must leave the batch before its
                // sequence can be freed.
                unsafe { sys::omlx_batch_remove(self.handle.raw.as_ptr(), *uid, &mut detached) };
            }
        }
    }
}

/// One conversation's cache and sampling state. Lives on the engine thread.
pub struct Sequence {
    raw: NonNull<sys::omlx_seq>,
    _engine: Rc<Handle>,
}

impl Sequence {
    /// Runs `tokens` through the model, appends them to the cache and returns
    /// the number of tokens the cache holds. On failure the cache is unchanged.
    pub fn prefill(&mut self, tokens: &[u32]) -> Result<u32, Error> {
        let mut result = sys::omlx_prefill_result {
            struct_size: struct_size::<sys::omlx_prefill_result>(),
            cache_tokens: 0,
        };
        // SAFETY: the sequence is alive and detached; tokens is valid for its length.
        check(unsafe {
            sys::omlx_prefill(
                self.raw.as_ptr(),
                tokens.as_ptr(),
                tokens.len(),
                &mut result,
            )
        })?;
        Ok(result.cache_tokens)
    }

    /// Copies the cache tokens in `tokens` into host memory. The end bound
    /// may be [`crate::CACHE_END`].
    pub fn extract(&self, tokens: Range<u32>) -> Result<Payload, Error> {
        let mut raw = ptr::null_mut();
        // SAFETY: the sequence is alive and the out pointer is valid.
        check(unsafe {
            sys::omlx_cache_extract(self.raw.as_ptr(), tokens.start, tokens.end, &mut raw)
        })?;
        NonNull::new(raw)
            .map(Payload::from_raw)
            .ok_or_else(|| Error::Internal("payload handle is null".to_owned()))
    }

    /// Fills the empty cache from blocks that cover consecutive token ranges.
    /// Each block lists keys then values for each layer; names are not read.
    /// A block that does not fit the model is [`Error::CacheCorrupt`] and
    /// leaves the cache empty.
    pub fn restore(&mut self, blocks: &[&[TensorView<'_>]]) -> Result<(), Error> {
        let mut raw_views = Vec::with_capacity(blocks.len());
        for block in blocks {
            let mut views = Vec::with_capacity(block.len());
            for tensor in *block {
                let mut shape = [0u64; sys::OMLX_MAX_DIMS];
                shape
                    .get_mut(..tensor.shape.len())
                    .ok_or_else(|| {
                        Error::CacheCorrupt("cache block has too many dimensions".to_owned())
                    })?
                    .copy_from_slice(&tensor.shape);
                views.push(sys::omlx_tensor_view {
                    struct_size: struct_size::<sys::omlx_tensor_view>(),
                    dtype: tensor.dtype.code(),
                    ndim: tensor.shape.len() as u32,
                    reserved: 0,
                    shape,
                    data: tensor.data.as_ptr().cast(),
                    nbytes: tensor.data.len(),
                    name: ptr::null(),
                });
            }
            raw_views.push(views);
        }
        let raw_blocks: Vec<sys::omlx_cache_block> = raw_views
            .iter()
            .map(|views| sys::omlx_cache_block {
                struct_size: struct_size::<sys::omlx_cache_block>(),
                reserved: 0,
                views: views.as_ptr(),
                n_views: views.len(),
            })
            .collect();
        // SAFETY: raw_blocks and raw_views outlive the call and the engine copies the bytes.
        check(unsafe {
            sys::omlx_cache_restore(self.raw.as_ptr(), raw_blocks.as_ptr(), raw_blocks.len())
        })
    }
}

impl Drop for Sequence {
    fn drop(&mut self) {
        // SAFETY: a sequence owned by safe code is detached: Engine::insert takes
        // ownership and Engine::drop detaches its rows first.
        unsafe { sys::omlx_seq_free(self.raw.as_ptr()) };
    }
}
