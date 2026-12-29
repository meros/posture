//! Bindings to the FFmpeg on this computer. They are made here and not checked in because the
//! layout of FFmpeg's structures changes with its major version.

fn main() {
    println!("cargo:rerun-if-changed=ffmpeg.h");
    let mut include = Vec::new();
    for (lib, least) in [
        ("libavformat", "60"),
        ("libavcodec", "60"),
        ("libavfilter", "9"),
        ("libavutil", "58"),
        ("libswscale", "7"),
        ("libva", "1.0"),
    ] {
        let found = pkg_config::Config::new()
            .atleast_version(least)
            .probe(lib)
            .unwrap_or_else(|e| panic!("the video player needs {lib}: {e}"));
        include.extend(found.include_paths);
    }
    include.dedup();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    let bindings = bindgen::Builder::default()
        .header("ffmpeg.h")
        .clang_args(include.iter().map(|p| format!("-I{}", p.display())))
        .allowlist_function(
            "av_(packet|frame|hwframe|hwdevice|buffer|strerror|seek|read|find_best|guess|log_set|dict)_.*\
             |av_(strerror|read_frame|seek_frame|find_best_stream|get_pix_fmt_name)\
             |avformat_(open_input|find_stream_info|close_input|alloc_context)\
             |avcodec_(alloc_context3|free_context|open2|send_packet|receive_frame|send_frame|receive_packet|flush_buffers\
             |parameters_to_context|find_decoder|find_decoder_by_name|find_encoder|get_hw_config|get_name|get_hw_frames_parameters)\
             |avfilter_(graph_alloc|graph_free|graph_alloc_filter|graph_config|get_by_name|init_str|link)\
             |av_(buffersrc_parameters_alloc|buffersrc_parameters_set|buffersrc_add_frame|buffersink_get_frame|free)\
             |sws_(getContext|scale|freeContext|getCoefficients|setColorspaceDetails)\
             |vaSyncSurface",
        )
        .allowlist_type("SwsFlags|AVPixelFormat|AVCodecID|AVDRMFrameDescriptor|AVVAAPIDeviceContext|AVHWDeviceContext|AVHWFramesContext|AVERROR.*")
        .allowlist_var("AV_.*|AVSEEK.*|AVCOL_.*|AVMEDIA_.*|AVDISCARD_.*|SWS_.*")
        .prepend_enum_name(false)
        .derive_debug(false)
        .layout_tests(false)
        .generate()
        .expect("bindings to FFmpeg")
        .to_string()
        // Edition 2024 wants the word, which this bindgen does not write yet.
        .replace("\nextern \"C\" {", "\nunsafe extern \"C\" {");
    std::fs::write(out.join("ffmpeg.rs"), bindings).expect("a writable OUT_DIR");
}
