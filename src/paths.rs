//! Finds the files that ship with the app, installed or in the source tree.
use std::path::PathBuf;

fn shipped(installed: &str, development: PathBuf) -> PathBuf {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("share/voice-me").join(installed)));
    beside.filter(|path| path.exists()).unwrap_or(development)
}

/// The word lists of the engine's text front-end.
pub fn engine_data() -> PathBuf {
    shipped("neutts-data", PathBuf::from(env!("NEUTTS_BUILD_DIR")).join("neutts-data"))
}

pub fn stock_voices() -> PathBuf {
    shipped("voices", PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/neutts/neutts/voices"))
}
