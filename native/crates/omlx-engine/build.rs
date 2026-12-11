// SPDX-License-Identifier: Apache-2.0
//! Points the test binaries of this crate at the directory that holds `libmlx`.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let mlx_lib_dir = env::var("DEP_OMLX_ENGINE_MLX_LIB_DIR")
        .expect("omlx-engine-sys exports the libmlx directory");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{mlx_lib_dir}");
}
