//! Builds the official NeuTTS runtime as a private shared library, with telemetry compiled out.
use std::{env, path::PathBuf};

fn main() {
    let runtime =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("vendor/neutts/runtime");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", runtime.join("VERSION").display());
    println!("cargo:rerun-if-changed={}", runtime.join("include/neutts.h").display());
    assert!(
        runtime.join("third_party/ggml/CMakeLists.txt").exists(),
        "the NeuTTS runtime is missing: run `git submodule update --init --recursive`"
    );

    let out = cmake::Config::new(&runtime)
        .profile("Release")
        .define("NEUTTS_SHARED", "ON")
        .define("NEUTTS_TELEMETRY_DEFAULT", "-1")
        .define("NEUTTS_TELEMETRY_URL", "")
        // Every processor with AVX2, not just the one that builds the package.
        .define("GGML_NATIVE", "OFF")
        .define("GGML_AVX2", "ON")
        .define("GGML_FMA", "ON")
        .define("GGML_F16C", "ON")
        .define("GGML_BMI2", "ON")
        .build_target("neutts")
        .build();
    let build = out.join("build");
    println!("cargo:rustc-link-search=native={}", build.display());
    println!("cargo:rustc-link-lib=dylib=neutts");
    // Installed: /usr/bin/voice-me with /usr/lib/voice-me. In the source tree: the build folder.
    println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib/voice-me");
    println!("cargo:rerun-if-env-changed=VOICE_ME_PACKAGE");
    if env::var_os("VOICE_ME_PACKAGE").is_none() {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", build.display());
    }
    println!("cargo:rustc-env=NEUTTS_BUILD_DIR={}", build.display());
}
