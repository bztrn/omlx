// SPDX-License-Identifier: Apache-2.0
//! Builds `native/engine` with CMake and links it together with MLX.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let engine_dir = manifest_dir.join("../../engine");
    for path in ["CMakeLists.txt", "include", "src"] {
        println!("cargo:rerun-if-changed={}", engine_dir.join(path).display());
    }
    println!("cargo:rerun-if-env-changed=MLX_ROOT");
    println!("cargo:rerun-if-env-changed=CMAKE_PREFIX_PATH");

    let install_dir = cmake::Config::new(&engine_dir)
        .define("OMLX_ENGINE_BUILD_TESTS", "OFF")
        .build();
    let lib_dir = install_dir.join("lib");
    let mlx_lib_dir = fs::read_to_string(lib_dir.join("mlx_library_dir.txt"))
        .expect("the engine build records where libmlx lives");
    let mlx_lib_dir = mlx_lib_dir.trim();

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=omlx_engine");
    println!("cargo:rustc-link-search=native={mlx_lib_dir}");
    println!("cargo:rustc-link-lib=dylib=mlx");
    let cxx_runtime = if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        "c++"
    } else {
        "stdc++"
    };
    println!("cargo:rustc-link-lib=dylib={cxx_runtime}");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{mlx_lib_dir}");
    println!("cargo:mlx_lib_dir={mlx_lib_dir}");
}
