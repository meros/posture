//! The part of FFmpeg and libva that the player uses, made by build.rs.

#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    dead_code,
    unused_imports,
    unsafe_op_in_unsafe_fn,
    missing_unsafe_on_extern,
    clippy::all
)]
include!(concat!(env!("OUT_DIR"), "/ffmpeg.rs"));
