use clap::Parser;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use rustkvm::cli::{Cli, DesktopCapture};
use rustkvm::hardware::kms::{PlaneLayout, discover};
use rustkvm::pipeline::{VideoConfig, kms_timing_filters, raw_frame_nv12};

fn desktop_plane() -> PlaneLayout {
    PlaneLayout {
        framebuffer_size: (1920, 1080),
        desktop_size: (1920, 1080),
        crtc_position: (0, 0),
        crtc_size: (1920, 1080),
        source_position: (0, 0),
        source_size: (1920 << 16, 1080 << 16),
        rotation: 1,
        linear: true,
    }
}

#[test]
fn kms_rejects_layouts_that_would_misalign_absolute_input_or_corrupt_the_image() {
    desktop_plane().validate().unwrap();
    let mut rotated = desktop_plane();
    rotated.rotation = 2;
    let mut compressed = desktop_plane();
    compressed.linear = false;
    let mut oversized = desktop_plane();
    oversized.framebuffer_size = (3840, 1080);
    let mut offset = desktop_plane();
    offset.crtc_position = (1920, 0);
    let mut scaled = desktop_plane();
    scaled.crtc_size = (1280, 720);
    let mut cropped = desktop_plane();
    cropped.source_position = (64 << 16, 0);
    let mut source_scaled = desktop_plane();
    source_scaled.source_size = (1280 << 16, 720 << 16);
    for layout in [rotated, compressed, oversized, offset, scaled, cropped, source_scaled] {
        assert!(layout.validate().is_err(), "unexpectedly accepted {layout:?}");
    }
}

#[test]
fn kms_discovery_reports_a_missing_card_without_panicking() {
    let missing = tempfile::tempdir().unwrap().path().join("no-drm-device");
    let error = discover(missing.to_str().unwrap()).unwrap_err();
    assert!(error.to_string().contains("open DRM device"));
}

#[test]
fn kms_is_the_default_and_its_configuration_survives_cli_conversion() {
    let cli = Cli::try_parse_from(["rustkvm_app"]).unwrap();
    assert_eq!(cli.video.desktop_capture, DesktopCapture::Kms);
    for backend in ["kms", "auto"] {
        let cli = Cli::try_parse_from([
            "rustkvm_app",
            "--control-mode",
            "desktop",
            "--desktop-capture",
            backend,
            "--desktop-drm-device",
            "/dev/dri/card7",
            "--desktop-fps",
            "120",
        ])
        .unwrap();
        let config = VideoConfig::from_cli(&cli.video, 1.0);
        assert_eq!(config.desktop_drm_device, "/dev/dri/card7");
        assert_eq!(config.desktop_capture, cli.video.desktop_capture);
        assert_eq!(config.desktop_fps, Some(120));
        assert_eq!(config.fps, 60);
    }
    assert!(Cli::try_parse_from(["rustkvm_app", "--desktop-capture", "unknown"]).is_err());
}

fn raw_sample(format: &str) -> gst::Sample {
    gst::init().unwrap();
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc num-buffers=1 pattern=red ! video/x-raw,format={format},width=320,height=240 ! appsink name=sink sync=false"
    )).unwrap().downcast::<gst::Pipeline>().unwrap();
    let sink = pipeline.by_name("sink").unwrap().downcast::<gst_app::AppSink>().unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let sample = sink.try_pull_sample(gst::ClockTime::from_seconds(3));
    pipeline.set_state(gst::State::Null).unwrap();
    sample.expect("test video frame")
}

#[test]
fn bgrx_snapshot_is_converted_for_existing_nv12_ocr_consumers() {
    let input = raw_sample("BGRx");
    let output = raw_frame_nv12(&input).unwrap();
    let info = gst_video::VideoInfo::from_caps(output.caps().unwrap()).unwrap();
    assert_eq!(info.format(), gst_video::VideoFormat::Nv12);
    assert_eq!((info.width(), info.height()), (320, 240));
    assert!(output.buffer().unwrap().size() >= 320 * 240 * 3 / 2);
    let mapped = output.buffer().unwrap().map_readable().unwrap();
    // A red frame has mid-level luma and a stronger V than U component;
    // accidentally treating BGRx as NV12 would not satisfy either condition.
    assert!((40..150).contains(&mapped[0]));
    let uv = info.offset()[1];
    assert!(mapped[uv + 1] > mapped[uv]);
}

#[test]
fn native_nv12_snapshots_keep_their_original_buffer() {
    let input = raw_sample("NV12");
    let output = raw_frame_nv12(&input).unwrap();
    assert_eq!(input.buffer(), output.buffer());
    assert_eq!(input.caps(), output.caps());
}

#[test]
fn snapshot_conversion_rejects_missing_caps() {
    gst::init().unwrap();
    assert!(raw_frame_nv12(&gst::Sample::builder().build()).is_err());
}

#[test]
fn kms_timing_caps_preserve_negotiated_pixel_format_and_dimensions() {
    let input = raw_sample("BGRx");
    let mut caps = input.caps_owned().unwrap();
    caps.make_mut().structure_mut(0).unwrap().set("framerate", gst::Fraction::new(0, 1));
    let pipeline = gst::Pipeline::new();
    let source = gst_app::AppSrc::builder().caps(&caps).format(gst::Format::Time).build();
    let filters = kms_timing_filters(60, true).unwrap();
    let sink = gst_app::AppSink::builder().sync(false).build();
    let elements: Vec<_> =
        std::iter::once(source.upcast_ref()).chain(&filters).chain([sink.upcast_ref()]).collect();
    pipeline.add_many(elements.iter().copied()).unwrap();
    gst::Element::link_many(elements).unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    source.push_buffer(input.buffer_owned().unwrap()).unwrap();
    let output = sink.try_pull_sample(gst::ClockTime::from_seconds(3));
    let source_caps = source.static_pad("src").unwrap().current_caps().unwrap();
    pipeline.set_state(gst::State::Null).unwrap();
    let output = output.expect("retimed frame");
    let info = gst_video::VideoInfo::from_caps(output.caps().unwrap()).unwrap();
    assert_eq!(info.format(), gst_video::VideoFormat::Bgrx);
    assert_eq!((info.width(), info.height()), (320, 240));
    assert_eq!(info.fps(), gst::Fraction::new(60, 1));
    assert_eq!(
        gst_video::VideoInfo::from_caps(&source_caps).unwrap().fps(),
        gst::Fraction::new(0, 1)
    );
    assert_eq!(input.buffer(), output.buffer());
    assert!(kms_timing_filters(0, true).is_err());
}
