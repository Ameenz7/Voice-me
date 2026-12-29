//! Raw declarations for the parts of `neutts.h` the app uses.
use std::ffi::{c_char, c_int, c_void};

#[repr(C)]
pub struct Model(c_void);
#[repr(C)]
pub struct Voice(c_void);
#[repr(C)]
pub struct Audio(c_void);

#[repr(C)]
pub struct Options {
    pub n_threads: c_int,
    pub data_dir: *const c_char,
    pub neural_engine: c_int,
    pub telemetry: c_int,
    pub reserved: [c_int; 4],
}

#[repr(C)]
pub struct StreamOptions {
    pub sentences: c_int,
    pub reserved: [c_int; 7],
}

pub type AudioCallback = extern "C" fn(*const f32, usize, *mut c_void) -> c_int;
pub type SourcesCallback = extern "C" fn(c_int, *const usize, *const usize, *mut c_void);
pub type WordCallback = extern "C" fn(c_int, *const c_char, f64, f64, *mut c_void);

unsafe extern "C" {
    pub fn neutts_version() -> *const c_char;
    pub fn neutts_last_error() -> *const c_char;
    pub fn neutts_options_default() -> Options;
    pub fn neutts_model_open(
        backbone: *const c_char,
        decoder: *const c_char,
        options: *const Options,
        out: *mut *mut Model,
    ) -> c_int;
    pub fn neutts_model_close(model: *mut Model);
    pub fn neutts_voice_open(
        model: *mut Model,
        path: *const c_char,
        transcript: *const c_char,
        language: *const c_char,
        out: *mut *mut Voice,
    ) -> c_int;
    pub fn neutts_voice_close(voice: *mut Voice);
    pub fn neutts_voice_create_ex(
        model: *mut Model,
        encoder: *const c_char,
        samples: *const f32,
        n: usize,
        rate: c_int,
        transcript: *const c_char,
        language: *const c_char,
        out_path: *const c_char,
        warnings: *mut u32,
    ) -> c_int;
    pub fn neutts_stream_options_default() -> StreamOptions;
    pub fn neutts_synthesize_stream_ex(
        model: *mut Model,
        voice: *const Voice,
        text: *const c_char,
        language: *const c_char,
        seed: u64,
        options: *const StreamOptions,
        on_audio: AudioCallback,
        on_sources: Option<SourcesCallback>,
        on_word: Option<WordCallback>,
        user: *mut c_void,
        out: *mut *mut Audio,
    ) -> c_int;
    pub fn neutts_audio_cut_short(audio: *const Audio) -> c_int;
    pub fn neutts_audio_free(audio: *mut Audio);
}
