use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::StreamExt;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use tracing::{debug, error, info, warn};

use crate::video::VideoInputState;

type RawFrameWaiters = parking_lot::Mutex<Vec<tokio::sync::oneshot::Sender<gst::Sample>>>;

#[derive(Debug, Clone)]
pub struct VideoConfig {
    pub(crate) control_mode: rkbmc_proto::remote::ControlMode,
    pub(crate) desktop_display: String,
    pub desktop_capture: crate::cli::DesktopCapture,
    pub desktop_drm_device: String,
    pub desktop_fps: Option<u32>,
    pub device: String,
    pub(crate) test_pattern: bool,
    pub encoder: crate::cli::VideoEncoder,
    pub bitrate: u32,
    pub max_bitrate: u32,
    pub gop_size: Option<i32>,
    pub rc_mode: crate::cli::RateControlMode,
    pub level: String,
    pub profile: Option<String>,
    pub fps: u32,
}

/// H.264 profiles mpph264enc can produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum H264Profile {
    /// Emitted as Constrained Baseline (constraint_set0 and set1 both set).
    Baseline,
    Main,
    High,
}

impl H264Profile {
    #[inline]
    pub const fn as_gst_str(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Main => "main",
            Self::High => "high",
        }
    }

    /// Profile named by an SDP `profile-level-id` (RFC 6184: profile_idc,
    /// profile-iop and level_idc as hex). Profiles the encoder cannot produce,
    /// such as High 4:4:4, yield `None`.
    pub fn from_profile_level_id(profile_level_id: &str) -> Option<Self> {
        let profile_idc = u8::from_str_radix(profile_level_id.get(0..2)?, 16).ok()?;
        match profile_idc {
            0x42 => Some(Self::Baseline),
            0x4d => Some(Self::Main),
            0x64 => Some(Self::High),
            _ => None,
        }
    }
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            control_mode: rkbmc_proto::remote::ControlMode::Hdmi,
            desktop_display: ":0".to_owned(),
            desktop_capture: crate::cli::DesktopCapture::default(),
            desktop_drm_device: "/dev/dri/card0".to_owned(),
            desktop_fps: None,
            device: "/dev/video0".to_string(),
            test_pattern: false,
            encoder: crate::cli::VideoEncoder::default(),
            bitrate: 20_000_000,
            max_bitrate: 60_000_000,
            gop_size: None,
            rc_mode: crate::cli::RateControlMode::default(),
            level: "5.2".to_string(),
            profile: None,
            fps: 60,
        }
    }
}

impl VideoConfig {
    pub fn from_cli(args: &crate::cli::VideoArgs, quality: f32) -> Self {
        let q = quality.clamp(0.1, 2.0);
        Self {
            control_mode: args.control_mode.into(),
            desktop_display: args.desktop_display.clone(),
            desktop_capture: args.desktop_capture,
            desktop_drm_device: args.desktop_drm_device.clone(),
            desktop_fps: args.desktop_fps,
            device: args.video_device.clone(),
            test_pattern: args.video_test_pattern,
            encoder: args.video_encoder,
            bitrate: (args.video_bitrate as f32 * q) as u32,
            max_bitrate: (args.video_max_bitrate as f32 * q) as u32,
            gop_size: args.video_gop,
            rc_mode: args.video_rc_mode,
            level: args.video_level.clone(),
            profile: args.video_profile.clone(),
            fps: args.video_fps.max(1),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct AudioConfig {
    device: String,
    desktop_server: Option<String>,
    sample_rate: u32,
    channels: u32,
    bitrate: i32,
}

impl AudioConfig {
    pub(crate) fn from_cli(args: &crate::cli::AudioArgs) -> Self {
        Self {
            device: args.audio_device.clone(),
            desktop_server: args.desktop_audio_server.clone(),
            sample_rate: args.audio_sample_rate,
            channels: args.audio_channels,
            bitrate: args.audio_bitrate,
        }
    }
}

/// Seconds between periodic IDRs when no GOP is configured. A 4K IDR is
/// several hundred KB and takes ~25 ms to send, so the frames behind it arrive
/// late; at one IDR per second that is a visible hitch every second (measured
/// on the T6: frame-gap p99 46 ms at 1 s, 16.6 ms at 10 s). Viewers that lose
/// a frame ask for an IDR with a PLI, so a long GOP does not delay recovery.
const GOP_SECONDS: i32 = 10;

/// Minimum spacing of keyframes forced by viewer requests (PLI/FIR), so one
/// misbehaving client cannot make the encoder emit nothing but IDRs.
const KEYFRAME_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

pub(crate) enum CapturePath {
    Standard,
    Kms(crate::hardware::kms::KmsMonitor),
    HdmiDmabuf,
}

struct VideoPipeline {
    pipeline: gst::Pipeline,
    appsink: gst_app::AppSink,
    encoder: gst::Element,
    valve: gst::Element,
    running: Arc<AtomicBool>,
    /// The task reading the pipeline's bus, ended by `stop`.
    bus_watcher: parking_lot::Mutex<Option<tokio::task::JoinHandle<()>>>,
    raw_frame_waiters: Arc<RawFrameWaiters>,
    raw_frame_requested: Arc<AtomicBool>,
    /// When the oldest unanswered keyframe request was made; the encoder
    /// output probe logs how long it took to produce the keyframe.
    keyframe_requested_at: Arc<parking_lot::Mutex<Option<std::time::Instant>>>,
    /// When a keyframe was last forced, to rate-limit PLI-driven requests.
    keyframe_forced_at: parking_lot::Mutex<Option<std::time::Instant>>,
    capture_src: gst::Element,
    /// Raw frames the capture source has pushed, paused encoding included.
    raw_frames: Arc<AtomicU64>,
    capture_active: AtomicBool,
    hdmi_dma: Option<crate::hardware::hdmi_dmabuf::Bridge>,
    capture_path: CapturePath,
}

fn video_input_state(pad: &gst::Pad) -> Option<VideoInputState> {
    let caps = pad.current_caps()?;
    let info = gst_video::VideoInfo::from_caps(&caps).ok()?;
    let fps = info.fps();
    Some(VideoInputState {
        ready: true,
        error: None,
        width: info.width(),
        height: info.height(),
        frame_per_second: f64::from(fps.numer()) / f64::from(fps.denom()),
    })
}

impl VideoPipeline {
    fn new(
        config: VideoConfig,
        hdmi_dma: Option<crate::hardware::hdmi_dmabuf::Bridge>,
    ) -> Result<Self> {
        if config.bitrate == 0 || config.max_bitrate == 0 {
            anyhow::bail!("Bitrate must be non-zero");
        }
        if config.max_bitrate < config.bitrate {
            anyhow::bail!("Max bitrate must be >= bitrate");
        }
        if let Some(gop) = config.gop_size
            && gop == 0
        {
            anyhow::bail!("GOP size must be non-zero (-1 for FPS, positive for specific value)");
        }
        let pipeline = gst::Pipeline::new();

        let desktop = config.control_mode == rkbmc_proto::remote::ControlMode::Desktop;
        let kms = if desktop && config.desktop_capture != crate::cli::DesktopCapture::X11 {
            anyhow::ensure!(
                gst::ElementFactory::find("kmssrc").is_some(),
                "kmssrc plugin is unavailable"
            );
            Some(
                crate::hardware::kms::discover(&config.desktop_drm_device)
                    .context("cannot configure KMS desktop capture")?,
            )
        } else {
            None
        };
        let target_fps =
            if desktop { config.desktop_fps.unwrap_or(config.fps) } else { config.fps };
        let fps = kms.as_ref().map_or(target_fps, |capture| target_fps.min(capture.refresh)).max(1);
        let vblank_pacing = kms.as_ref().is_some_and(|capture| target_fps >= capture.refresh);
        let capture_src = if let Some(capture) = &kms {
            info!(
                plane = capture.plane,
                crtc = u32::from(capture.crtc),
                connector = capture.connector,
                width = capture.width,
                height = capture.height,
                fps,
                "capturing KMS desktop through DMA-BUF; hardware cursor is not included"
            );
            let source = gst::ElementFactory::make("kmssrc")
                .property("driver-name", &capture.driver)
                .property("connector-id", capture.connector)
                .property("crtc-id", u32::from(capture.crtc))
                .property("plane-id", capture.plane)
                // This desktop can update an existing FB without flipping it.
                .property("sync-fb", false)
                .property("sync-vblank", true)
                // Keep a ceiling if a DRM vblank wait fails.
                .property("framerate-limit", if vblank_pacing { 2 * fps } else { fps })
                .property("do-timestamp", true);
            if capture.bus_id.is_empty() {
                source
            } else {
                source.property("bus-id", &capture.bus_id)
            }
        } else if desktop {
            gst::ElementFactory::make("ximagesrc")
                .property("display-name", &config.desktop_display)
                .property("use-damage", true)
                .property("show-pointer", true)
                .property("do-timestamp", true)
        } else if config.test_pattern {
            gst::ElementFactory::make("videotestsrc")
                .property("is-live", true)
                .property_from_str("pattern", "ball")
        } else {
            let source = gst::ElementFactory::make("v4l2src").property("device", &config.device);
            if hdmi_dma.is_some() { source.property_from_str("io-mode", "dmabuf") } else { source }
        }
        .name("capture_src")
        .build()
        .context("Failed to create video source")?;

        let raw_processing = if kms.is_some() {
            kms_timing_filters(fps, vblank_pacing)?
        } else {
            let framerate =
                gst::Fraction::new(i32::try_from(fps).context("video FPS exceeds i32")?, 1);
            let mut nv12 = gst_video::VideoCapsBuilder::new().format(gst_video::VideoFormat::Nv12);
            if config.test_pattern && !desktop {
                nv12 = nv12.width(1280).height(720).framerate(framerate);
            }
            let rate = gst_video::VideoCapsBuilder::new().framerate(framerate).build();
            vec![
                gst::ElementFactory::make("videoconvert").build()?,
                gst::ElementFactory::make("capsfilter")
                    .name("nv12_capsfilter")
                    .property("caps", nv12.build())
                    .build()?,
                gst::ElementFactory::make("videorate").property("drop-only", true).build()?,
                gst::ElementFactory::make("capsfilter")
                    .name("rate_capsfilter")
                    .property("caps", rate)
                    .build()?,
            ]
        };

        let queue = gst::ElementFactory::make("queue")
            .property("max-size-buffers", 2u32)
            .property_from_str("leaky", "downstream")
            .build()
            .context("Failed to create queue")?;

        // One-shot snapshots need capture without encoding. Sticky caps still
        // reach the encoder while this valve is closed.
        let valve = gst::ElementFactory::make("valve")
            .name("encode_valve")
            .property_from_str("drop-mode", "forward-sticky-events")
            .property("drop", true)
            .build()
            .context("Failed to create valve")?;

        let encoder_name = config.encoder.gst_element_name();
        info!("Creating {} encoder for {}", encoder_name, config.encoder.codec_name());

        let mut encoder_builder = gst::ElementFactory::make(encoder_name)
            .name(encoder_name)
            .property_from_str("rc-mode", config.rc_mode.as_gst_str())
            .property_from_str("level", &config.level)
            .property("bps", config.bitrate)
            .property("bps-max", config.max_bitrate);

        if let Some(ref profile) = config.profile {
            encoder_builder = encoder_builder.property_from_str("profile", profile);
        }

        let encoder = encoder_builder
            .build()
            .with_context(|| format!("Failed to create {}", encoder_name))?;

        if (kms.is_some() || hdmi_dma.is_some()) && encoder.find_property("max-pending").is_some() {
            encoder.set_property("max-pending", 2u32);
        }

        if let Some(gop) = config.gop_size {
            encoder.set_property("gop", gop);
        }

        let keyframe_requested_at: Arc<parking_lot::Mutex<Option<std::time::Instant>>> =
            Arc::default();
        let probe_requested_at = keyframe_requested_at.clone();
        let is_h264 = matches!(config.encoder, crate::cli::VideoEncoder::H264);
        let last_profile_idc = AtomicU8::new(0);
        encoder.static_pad("src").context("Encoder has no src pad")?.add_probe(
            gst::PadProbeType::BUFFER,
            move |_pad, info| {
                // Decide by the bitstream, not the buffer flags: the MPP encoder
                // does not reliably clear DELTA_UNIT on IDR frames.
                if is_h264
                    && let Some(buffer) = info.buffer()
                    && let Ok(map) = buffer.map_readable()
                    && contains_h264_idr(map.as_slice())
                {
                    if let Some(idc) = h264_sps_profile_idc(map.as_slice())
                        && last_profile_idc.swap(idc, Ordering::Relaxed) != idc
                    {
                        info!(profile_idc = idc, "encoder SPS profile");
                    }
                    let delta = buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
                    match probe_requested_at.lock().take() {
                        Some(at) => info!(
                            elapsed_ms = at.elapsed().as_millis() as u64,
                            delta_flag = delta,
                            "encoder emitted IDR after request"
                        ),
                        None => debug!(delta_flag = delta, "encoder emitted periodic IDR"),
                    }
                }
                gst::PadProbeReturn::Ok
            },
        );

        let parser_name = config.encoder.parser_element_name();
        let parser = gst::ElementFactory::make(parser_name)
            .property("config-interval", -1i32)
            .property("disable-passthrough", true)
            .build()
            .with_context(|| format!("Failed to create {}", parser_name))?;

        let appsink = gst_app::AppSink::builder()
            .name("video_appsink")
            .sync(false)
            .buffer_list(false)
            .max_buffers(2)
            .drop(true)
            .build();

        let mut elements = Vec::new();
        if let Some(bridge) = &hdmi_dma {
            pipeline.add_many([&capture_src, bridge.sink.upcast_ref()])?;
            capture_src.link(&bridge.sink)?;
            elements.push(bridge.source.upcast_ref());
        } else {
            elements.push(&capture_src);
        }
        elements.extend(raw_processing.iter());
        elements.extend([&queue, &valve, &encoder, &parser, appsink.upcast_ref()]);
        pipeline
            .add_many(elements.iter().copied())
            .context("Failed to add elements to pipeline")?;
        gst::Element::link_many(elements.iter().copied())
            .context("Failed to link video pipeline elements")?;

        // Counts raw frames for the supervisor's stall check.
        let raw_frames = Arc::new(AtomicU64::new(0));
        let probe_frames = raw_frames.clone();
        capture_src.static_pad("src").context("Video source has no src pad")?.add_probe(
            gst::PadProbeType::BUFFER,
            move |_pad, _info| {
                probe_frames.fetch_add(1, Ordering::Relaxed);
                gst::PadProbeReturn::Ok
            },
        );

        let raw_frame_waiters: Arc<RawFrameWaiters> = Arc::default();
        let raw_frame_requested = Arc::new(AtomicBool::new(false));
        // The probe only takes a buffer ref when a snapshot is pending, so the
        // steady-state cost per frame is a single relaxed atomic load.
        let probe_waiters = raw_frame_waiters.clone();
        let probe_requested = raw_frame_requested.clone();
        // On the valve's input, so snapshots work while encoding is paused.
        valve.static_pad("sink").context("Valve has no sink pad")?.add_probe(
            gst::PadProbeType::BUFFER,
            move |pad, info| {
                if !probe_requested.swap(false, Ordering::AcqRel) {
                    return gst::PadProbeReturn::Ok;
                }
                if let Some(buffer) = info.buffer() {
                    let caps = pad.current_caps();
                    let sample =
                        gst::Sample::builder().buffer(buffer).caps_if_some(caps.as_ref()).build();
                    for tx in std::mem::take(&mut *probe_waiters.lock()) {
                        let _ = tx.send(sample.clone());
                    }
                }
                gst::PadProbeReturn::Ok
            },
        );

        let running = Arc::new(AtomicBool::new(false));
        let encoder_for_state = encoder.clone();

        if config.gop_size.is_none() {
            let encoder_weak = encoder.downgrade();
            if let Some(sink) = encoder.static_pad("sink") {
                sink.connect_caps_notify(move |pad| {
                    if let Some(encoder) = encoder_weak.upgrade()
                        && let Some(caps) = pad.current_caps()
                        && let Ok(info) = gst_video::VideoInfo::from_caps(&caps)
                    {
                        let fps = info.fps();
                        let gop = (fps.numer() / fps.denom().max(1)).max(1) * GOP_SECONDS;
                        encoder.set_property("gop", gop);
                        info!(gop, "set GOP from negotiated frame rate");
                    }
                });
            }
        }

        let capture_path = match kms {
            Some(capture) => CapturePath::Kms(crate::hardware::kms::KmsMonitor {
                capture,
                device: config.desktop_drm_device,
            }),
            None if hdmi_dma.is_some() => CapturePath::HdmiDmabuf,
            None => CapturePath::Standard,
        };
        Ok(Self {
            pipeline,
            appsink,
            encoder: encoder_for_state,
            valve,
            running,
            bus_watcher: parking_lot::Mutex::new(None),
            raw_frame_waiters,
            raw_frame_requested,
            keyframe_requested_at,
            keyframe_forced_at: parking_lot::Mutex::new(None),
            capture_src,
            raw_frames,
            capture_active: AtomicBool::new(false),
            hdmi_dma,
            capture_path,
        })
    }

    pub fn request_raw_frame(&self) -> tokio::sync::oneshot::Receiver<gst::Sample> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.raw_frame_waiters.lock().push(tx);
        self.raw_frame_requested.store(true, Ordering::Release);
        rx
    }

    pub fn start(&self) -> Result<()> {
        info!("Setting video pipeline to PLAYING state...");

        // A streaming thread can post an error before set_state returns. Let
        // the bus watcher clear this flag without overwriting its result.
        self.running.store(true, Ordering::SeqCst);
        let state_result = self.pipeline.set_state(gst::State::Playing);
        match state_result {
            Ok(_) => info!("Video pipeline state change to PLAYING succeeded"),
            Err(e) => {
                self.running.store(false, Ordering::SeqCst);
                error!("Video pipeline state change failed: {:?}", e);
                anyhow::bail!("Failed to set pipeline to PLAYING state");
            }
        }

        info!("Video pipeline started, appsink should start receiving frames");
        self.capture_active.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn set_capture_active(&self, active: bool) -> Result<()> {
        if self.capture_active.load(Ordering::Relaxed) == active {
            return Ok(());
        }
        let state = if active { gst::State::Playing } else { gst::State::Ready };
        if let Err(error) = self.pipeline.set_state(state) {
            self.running.store(false, Ordering::SeqCst);
            return Err(error).context("change video capture activity");
        }
        self.capture_active.store(active, Ordering::Relaxed);
        if !active {
            if let Some(bridge) = &self.hdmi_dma {
                bridge.reset();
            }
            self.keyframe_requested_at.lock().take();
            self.keyframe_forced_at.lock().take();
        }
        info!(active, "video capture activity changed");
        Ok(())
    }

    /// Opens or closes the encoder valve. Returns whether this changed it.
    pub fn set_encoding_active(&self, active: bool) -> bool {
        let drop = !active;
        if self.valve.property::<bool>("drop") == drop {
            return false;
        }
        self.valve.set_property("drop", drop);
        info!(active, "video encoding {}", if active { "resumed" } else { "paused" });
        true
    }

    pub fn stop(&self) -> Result<()> {
        self.running.store(false, Ordering::SeqCst);
        if let Some(watcher) = self.bus_watcher.lock().take() {
            watcher.abort();
        }

        self.pipeline
            .set_state(gst::State::Null)
            .context("Failed to set pipeline to NULL state")?;

        info!("Video pipeline stopped");
        Ok(())
    }

    pub fn set_frame_callback<F>(&self, mut callback: F)
    where
        F: FnMut(bytes::Bytes, u64) + Send + 'static,
    {
        tracing::info!("Setting video frame callback on appsink");

        let start_time = std::time::Instant::now();
        let first_frame = Arc::new(AtomicBool::new(false));

        self.appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |appsink| {
                    tracing::debug!("Video appsink new_sample callback triggered");
                    let sample = appsink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer_owned().ok_or(gst::FlowError::Error)?;

                    if !first_frame.swap(true, Ordering::Relaxed) {
                        tracing::info!("First video frame received from GStreamer");
                    }

                    let pts_us = if let Some(pts) = buffer.pts() {
                        pts.nseconds() / 1000
                    } else {
                        start_time.elapsed().as_micros() as u64
                    };

                    let mapped =
                        buffer.into_mapped_buffer_readable().map_err(|_| gst::FlowError::Error)?;
                    let bytes = bytes::Bytes::from_owner(mapped);

                    crate::observability::metrics::VIDEO_FRAMES_TOTAL.inc();
                    callback(bytes, pts_us);

                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }

    pub fn set_state_callback<F>(&self, callback: F) -> Result<()>
    where
        F: FnMut(VideoInputState) + Send + 'static,
    {
        let bus = self.pipeline.bus().context("Video pipeline has no bus")?;
        let callback = Arc::new(parking_lot::Mutex::new(callback));

        // Report the format when the encoder input negotiates it, and again
        // whenever the source changes it.
        let sink = self.encoder.static_pad("sink").context("Video encoder has no sink pad")?;
        let on_caps = callback.clone();
        sink.connect_caps_notify(move |pad| {
            let Some(state) = video_input_state(pad) else { return };
            debug!(
                "Video format negotiated: {}x{} @ {:.1}fps",
                state.width, state.height, state.frame_per_second
            );
            (on_caps.lock())(state);
        });

        let running = self.running.clone();
        let mut messages = bus.stream();
        let watcher = tokio::spawn(async move {
            while let Some(msg) = messages.next().await {
                match msg.view() {
                    gst::MessageView::Error(err) => {
                        error!(
                            "GStreamer error from {:?}: {} ({:?})",
                            err.src().map(|s| s.path_string()),
                            err.error(),
                            err.debug()
                        );
                        (callback.lock())(VideoInputState {
                            ready: false,
                            error: Some(err.error().to_string()),
                            width: 0,
                            height: 0,
                            frame_per_second: 0.0,
                        });
                        running.store(false, Ordering::SeqCst);
                        break;
                    }
                    gst::MessageView::Warning(w) => {
                        warn!(
                            "GStreamer warning from {:?}: {}",
                            w.src().map(|s| s.path_string()),
                            w.error()
                        );
                    }
                    gst::MessageView::Eos(_) => {
                        info!("GStreamer pipeline EOS");
                        running.store(false, Ordering::SeqCst);
                        break;
                    }
                    _ => {}
                }
            }
        });
        if let Some(previous) = self.bus_watcher.lock().replace(watcher) {
            previous.abort();
        }
        Ok(())
    }
}

impl Drop for VideoPipeline {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Captures and encodes audio. Built once and kept stopped: it only
/// plays while [`AudioPipeline::set_active`] says somebody is listening, so an
/// idle device does not capture, encode Opus and chase capture overruns for
/// nobody.
struct AudioPipeline {
    pipeline: gst::Pipeline,
    capture: Option<gst::Bin>,
    appsink: gst_app::AppSink,
    /// The bus watcher lives while this is set (from `start` to `stop`).
    running: AtomicBool,
    activity: Arc<parking_lot::Mutex<AudioActivity>>,
    /// The task reading the pipeline's bus, ended by `stop`.
    bus_watcher: parking_lot::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[derive(Default)]
struct AudioActivity {
    active: bool,
    retry: Option<tokio::task::JoinHandle<()>>,
    capture_only: bool,
}

impl AudioPipeline {
    fn new(config: &AudioConfig, desktop_server: Option<&str>) -> Result<Self> {
        if config.sample_rate == 0 {
            anyhow::bail!("Sample rate must be non-zero");
        }
        if config.channels == 0 {
            anyhow::bail!("Channels must be non-zero");
        }
        if config.bitrate < 4000 || config.bitrate > 650000 {
            anyhow::bail!("Opus bitrate must be in range 4000-650000");
        }
        let pipeline = gst::Pipeline::new();

        let mixer = if desktop_server.is_none() {
            // ALSA can stall when HDMI audio goes away. Keep Opus paced by the
            // system clock so an audio gap cannot grow the video playout buffer.
            Some(
                gst::ElementFactory::make("audiomixer")
                    .property("force-live", true)
                    .property("ignore-inactive-pads", true)
                    .property("output-buffer-duration", 10_000_000_u64)
                    .build()
                    .context("Failed to create HDMI audio mixer")?,
            )
        } else {
            None
        };
        let source = match desktop_server {
            Some(server) => gst::ElementFactory::make("pulsesrc")
                .property("server", server)
                .property("device", "@DEFAULT_MONITOR@")
                .property("client-name", "RKBMC"),
            None => gst::ElementFactory::make("alsasrc")
                .property("device", &config.device)
                .property("provide-clock", false),
        }
        .property("buffer-time", 20000i64)
        .property("latency-time", 10000i64)
        .build()
        .context("Failed to create audio source")?;

        let audioconvert = gst::ElementFactory::make("audioconvert")
            .build()
            .context("Failed to create audioconvert")?;

        let audioresample = gst::ElementFactory::make("audioresample")
            .build()
            .context("Failed to create audioresample")?;

        let queue = gst::ElementFactory::make("queue")
            .property("max-size-buffers", 2u32)
            .property("max-size-bytes", 0u32)
            .property("max-size-time", 0u64)
            .property_from_str("leaky", "downstream")
            .build()
            .context("Failed to create audio queue")?;

        let opusenc = gst::ElementFactory::make("opusenc")
            .property("bitrate", config.bitrate)
            .property_from_str("frame-size", "10")
            .property("complexity", 4i32)
            .property("inband-fec", true)
            .property("dtx", false)
            .property_from_str("audio-type", "restricted-lowdelay")
            .build()
            .context("Failed to create opusenc")?;

        let appsink = gst_app::AppSink::builder()
            .name("audio_appsink")
            .sync(false)
            .buffer_list(false)
            .max_buffers(1)
            .drop(true)
            .build();

        pipeline.add_many([&opusenc, appsink.upcast_ref()])?;
        let capture_elements = [&source, &audioconvert, &audioresample, &queue];
        let capture = if let Some(mixer) = mixer {
            let capture = gst::Bin::with_name("hdmi-audio-capture");
            capture.add_many(capture_elements)?;
            gst::Element::link_many(capture_elements)
                .context("Failed to link HDMI audio capture")?;
            let output = queue.static_pad("src").context("HDMI audio queue has no source pad")?;
            capture.add_pad(&gst::GhostPad::with_target(&output)?)?;
            pipeline.add_many([capture.upcast_ref(), &mixer])?;
            capture.link(&mixer).context("Failed to link HDMI audio capture to mixer")?;
            let caps = gst::Caps::builder("audio/x-raw")
                .field("rate", 48_000_i32)
                .field("channels", config.channels as i32)
                .build();
            mixer.link_filtered(&opusenc, &caps).context("Failed to link HDMI audio encoder")?;
            Some(capture)
        } else {
            pipeline.add_many(capture_elements)?;
            gst::Element::link_many([&source, &audioconvert, &audioresample, &queue, &opusenc])
                .context("Failed to link audio capture and encoder")?;
            None
        };
        opusenc.link(&appsink).context("Failed to link audio sink")?;

        Ok(Self {
            pipeline,
            capture,
            appsink,
            running: AtomicBool::new(false),
            activity: Arc::default(),
            bus_watcher: parking_lot::Mutex::new(None),
        })
    }

    /// Starts watching the pipeline's bus. Capture itself starts with
    /// [`Self::set_active`].
    fn start(&self) -> Result<()> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let bus = self.pipeline.bus().context("Audio pipeline has no bus")?;
        let recovery = self.recovery();

        let mut messages = bus.stream();
        let watcher = tokio::spawn(async move {
            let mut overruns = OverrunWindow::default();
            while let Some(msg) = messages.next().await {
                match msg.view() {
                    gst::MessageView::Error(err) => {
                        error!(
                            "GStreamer audio error from {:?}: {} ({:?})",
                            err.src().map(|s| s.path_string()),
                            err.error(),
                            err.debug()
                        );
                        let capture_fault = recovery.capture.as_ref().is_some_and(|capture| {
                            err.src().is_some_and(|source| {
                                source == capture.upcast_ref::<gst::Object>()
                                    || source.has_as_ancestor(capture)
                            })
                        });
                        recovery.restart("error", capture_fault);
                    }
                    gst::MessageView::Warning(w) => {
                        debug!(
                            "GStreamer audio warning from {:?}: {}",
                            w.src().map(|s| s.path_string()),
                            w.error()
                        );
                        let from_capture =
                            w.src().is_some_and(|s| s.path_string().contains("GstAlsaSrc"));
                        if from_capture
                            && w.error().to_string().contains("Can't record audio fast enough")
                            && overruns.record(std::time::Instant::now())
                        {
                            overruns = OverrunWindow::default();
                            recovery.restart("capture overrun", true);
                        }
                    }
                    gst::MessageView::Eos(_) => {
                        info!("GStreamer audio pipeline EOS");
                        recovery.restart("EOS", false);
                    }
                    _ => {}
                }
            }
        });
        *self.bus_watcher.lock() = Some(watcher);
        Ok(())
    }

    fn recovery(&self) -> AudioRecovery {
        AudioRecovery {
            pipeline: self.pipeline.clone(),
            capture: self.capture.clone(),
            activity: self.activity.clone(),
        }
    }

    /// Starts or stops capture and encoding. A pipeline that cannot start now
    /// (no audio on the HDMI input, device busy) is retried in the background
    /// for as long as it stays active.
    fn set_active(&self, active: bool) {
        let mut activity = self.activity.lock();
        if activity.active == active {
            return;
        }
        activity.active = active;
        if active {
            match self.pipeline.set_state(gst::State::Playing) {
                Ok(_) => info!("audio capture started"),
                Err(e) => {
                    warn!("audio capture failed to start: {e}");
                    drop(activity);
                    self.recovery().restart("start failed", false);
                }
            }
        } else {
            let _ = self.stop_capture(&mut activity);
            info!("audio capture stopped");
        }
    }

    fn stop_capture(&self, activity: &mut AudioActivity) -> Result<()> {
        if let Some(retry) = activity.retry.take() {
            retry.abort();
        }
        let stopped = self.pipeline.set_state(gst::State::Null);
        if let Some(capture) = &self.capture {
            capture.set_locked_state(false);
        }
        stopped.context("Failed to set audio pipeline to NULL state")?;
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        self.running.store(false, Ordering::SeqCst);
        let mut activity = self.activity.lock();
        activity.active = false;
        if let Some(watcher) = self.bus_watcher.lock().take() {
            watcher.abort();
        }

        self.stop_capture(&mut activity)?;

        info!("Audio pipeline stopped");
        Ok(())
    }

    fn set_callback<F>(&self, mut callback: F)
    where
        F: FnMut(bytes::Bytes) + Send + 'static,
    {
        let first_frame = Arc::new(AtomicBool::new(false));

        self.appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |appsink| {
                    let sample = appsink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer_owned().ok_or(gst::FlowError::Error)?;

                    if !first_frame.swap(true, Ordering::Relaxed) {
                        tracing::info!("First audio frame received from GStreamer");
                    }

                    let mapped =
                        buffer.into_mapped_buffer_readable().map_err(|_| gst::FlowError::Error)?;
                    let bytes = bytes::Bytes::from_owner(mapped);

                    crate::observability::metrics::AUDIO_FRAMES_TOTAL.inc();
                    callback(bytes);

                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }
}

impl Drop for AudioPipeline {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

#[derive(Clone)]
struct AudioRecovery {
    pipeline: gst::Pipeline,
    capture: Option<gst::Bin>,
    activity: Arc<parking_lot::Mutex<AudioActivity>>,
}

impl AudioRecovery {
    fn restart(&self, reason: &'static str, capture_fault: bool) {
        let mut activity = self.activity.lock();
        if !activity.active {
            return;
        }
        let capture = self.capture.as_ref().filter(|_| capture_fault);
        let pending = activity.retry.is_some();
        if pending && (capture.is_some() || !activity.capture_only) {
            return;
        }
        activity.capture_only = capture.is_some();
        if let Some(capture) = capture {
            warn!(reason, "restarting HDMI audio capture");
            // Keep the mixer and encoder running while ALSA is reopened.
            capture.set_locked_state(true);
            let _ = capture.set_state(gst::State::Null);
        } else {
            warn!(reason, "restarting the audio pipeline");
            // A full restart must also control a capture bin locked by a local restart.
            if let Some(capture) = &self.capture {
                capture.set_locked_state(false);
            }
            let _ = self.pipeline.set_state(gst::State::Null);
        }
        if pending {
            return;
        }
        let recovery = self.clone();
        activity.retry = Some(tokio::spawn(async move {
            let mut failures = 0u32;
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let mut activity = recovery.activity.lock();
                if !activity.active {
                    return;
                }
                let capture = recovery.capture.as_ref().filter(|_| activity.capture_only);
                let result = if let Some(capture) = capture {
                    capture.set_locked_state(false);
                    let result =
                        capture.sync_state_with_parent().context("resume HDMI audio capture");
                    if result.is_err() {
                        capture.set_locked_state(true);
                        let _ = capture.set_state(gst::State::Null);
                    }
                    result
                } else {
                    recovery
                        .pipeline
                        .set_state(gst::State::Playing)
                        .context("resume audio pipeline")
                        .map(|_| ())
                };
                if result.is_ok() {
                    info!(reason, capture_only = capture.is_some(), "audio recovery completed");
                    activity.retry = None;
                    return;
                }
                if failures.is_multiple_of(60) {
                    warn!(failures, ?result, "audio restart failed, will keep retrying");
                }
                failures += 1;
            }
        }));
    }
}

/// Counts alsasrc "can't record fast enough" warnings. More than
/// [`Self::LIMIT`] of them within [`Self::WINDOW`] means capture is not
/// keeping up (or the HDMI source stopped its audio clock) and only a restart
/// resynchronises it.
#[derive(Debug, Default)]
pub struct OverrunWindow {
    started: Option<std::time::Instant>,
    count: u32,
}

impl OverrunWindow {
    pub const WINDOW: std::time::Duration = std::time::Duration::from_secs(2);
    pub const LIMIT: u32 = 10;

    /// Records one warning. Returns whether the pipeline should be restarted.
    pub fn record(&mut self, now: std::time::Instant) -> bool {
        if self.started.is_none_or(|t| now.duration_since(t) > Self::WINDOW) {
            self.started = Some(now);
            self.count = 0;
        }
        self.count += 1;
        self.count > Self::LIMIT
    }
}

pub(crate) struct PipelineManager {
    video: VideoPipeline,
    audio: Option<AudioPipeline>,
}

impl PipelineManager {
    pub(crate) fn new(
        video_config: VideoConfig,
        audio_config: &AudioConfig,
        hdmi_dma: Option<crate::hardware::hdmi_dmabuf::Bridge>,
    ) -> Result<Self> {
        let desktop = video_config.control_mode == rkbmc_proto::remote::ControlMode::Desktop;
        let video = VideoPipeline::new(video_config, hdmi_dma)?;
        let audio = if desktop {
            audio_config
                .desktop_server
                .as_deref()
                .map(|server| AudioPipeline::new(audio_config, Some(server)))
        } else {
            Some(AudioPipeline::new(audio_config, None))
        }
        .and_then(|result| {
            result
                .inspect_err(|error| warn!("Audio unavailable; continuing with video: {error:#}"))
                .ok()
        });

        Ok(Self { video, audio })
    }

    pub fn start(&self) -> Result<()> {
        self.video.start()?;
        if let Some(audio) = &self.audio {
            if let Err(e) = audio.start() {
                warn!("Audio pipeline failed to start (continuing without audio): {e:#}");
            }
        }
        Ok(())
    }

    /// Audio is captured and encoded only while this is set.
    pub fn set_audio_active(&self, active: bool) {
        if let Some(audio) = &self.audio {
            audio.set_active(active);
        }
    }

    pub fn stop(&self) -> Result<()> {
        self.video.stop()?;
        if let Some(audio) = &self.audio {
            audio.stop()?;
        }
        Ok(())
    }

    pub fn is_video_running(&self) -> bool {
        self.video.is_running()
    }

    pub(crate) fn set_capture_active(&self, active: bool) -> Result<()> {
        self.video.set_capture_active(active)
    }

    pub(crate) fn is_capture_active(&self) -> bool {
        self.video.capture_active.load(Ordering::Relaxed)
    }

    pub(crate) fn capture_path(&self) -> &CapturePath {
        &self.video.capture_path
    }

    pub fn set_video_callback<F>(&self, callback: F)
    where
        F: FnMut(bytes::Bytes, u64) + Send + 'static,
    {
        self.video.set_frame_callback(callback);
    }

    pub fn set_state_callback<F>(&self, callback: F) -> Result<()>
    where
        F: FnMut(VideoInputState) + Send + 'static,
    {
        self.video.set_state_callback(callback)
    }

    pub fn set_audio_callback<F>(&self, callback: F)
    where
        F: FnMut(bytes::Bytes) + Send + 'static,
    {
        if let Some(audio) = &self.audio {
            audio.set_callback(callback);
        }
    }

    pub fn set_video_bitrate(&self, bitrate: u32, max_bitrate: u32) -> Result<()> {
        if let Some(encoder) = self
            .video
            .pipeline
            .by_name("mpph264enc")
            .or_else(|| self.video.pipeline.by_name("mpph265enc"))
        {
            encoder.set_property("bps", bitrate);
            encoder.set_property("bps-max", max_bitrate);
            Ok(())
        } else {
            anyhow::bail!("Video encoder not found in pipeline")
        }
    }

    /// Switches the H.264 encoder's profile; mpph264enc applies it from the
    /// next frame. A no-op when the pipeline encodes another codec.
    pub fn set_h264_profile(&self, profile: H264Profile) {
        if let Some(encoder) = self.video.pipeline.by_name("mpph264enc") {
            encoder.set_property_from_str("profile", profile.as_gst_str());
        }
    }

    pub fn request_raw_frame(&self) -> tokio::sync::oneshot::Receiver<gst::Sample> {
        self.video.request_raw_frame()
    }

    /// Raw frames captured since this pipeline was built.
    pub fn raw_frames(&self) -> u64 {
        self.video.raw_frames.load(Ordering::Relaxed)
    }

    /// The caps the capture source negotiated, once it has.
    pub fn capture_caps(&self) -> Option<String> {
        self.video.capture_src.static_pad("src")?.current_caps().map(|c| c.to_string())
    }

    pub(crate) fn capture_state(&self) -> Option<VideoInputState> {
        video_input_state(&self.video.encoder.static_pad("sink")?)
    }

    /// Requests an IDR from the encoder.
    ///
    /// The request carries the current running time. An "as soon as possible"
    /// request (no running time) only works once per pipeline: GstVideoEncoder
    /// keeps it pending until the encoder outputs a frame flagged as a sync
    /// point, which the MPP encoder never does, and while one is pending it
    /// ignores every later ASAP request. Timed requests are only compared with
    /// the last forced request, so each one goes through.
    ///
    /// Requests are skipped while an earlier one is still waiting for its IDR
    /// (up to a GOP), so a burst of browser PLIs costs one keyframe, and so
    /// the encoder's never-cleared request queue grows by a few entries per
    /// session rather than per PLI.
    pub fn force_keyframe(&self) {
        {
            let requested_at = self.video.keyframe_requested_at.lock();
            if requested_at.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1)) {
                debug!("keyframe already requested, waiting for it");
                return;
            }
        }
        if self
            .video
            .keyframe_forced_at
            .lock()
            .is_some_and(|at| at.elapsed() < KEYFRAME_MIN_INTERVAL)
        {
            debug!("keyframe forced recently, skipping request");
            return;
        }
        self.force_keyframe_now();
    }

    /// Like [`Self::force_keyframe`] but never coalesced: a new viewer needs
    /// an IDR encoded after its connection is up, even if one is in flight.
    pub fn force_keyframe_now(&self) {
        *self.video.keyframe_forced_at.lock() = Some(std::time::Instant::now());
        self.video.keyframe_requested_at.lock().get_or_insert_with(std::time::Instant::now);
        let mut builder = gst_video::UpstreamForceKeyUnitEvent::builder().all_headers(true);
        if let Some(running_time) = self.video.encoder.current_running_time() {
            builder = builder.running_time(running_time);
        }
        let handled = self.video.encoder.send_event(builder.build());
        info!(handled, "keyframe requested");
        if !handled {
            warn!("force-keyframe event was not handled by encoder");
        }
    }

    /// Resumes encoding for a viewer (with a keyframe so it can decode at once)
    /// or pauses it when nobody is watching.
    pub fn set_encoding_active(&self, active: bool) {
        if self.video.set_encoding_active(active) && active {
            self.force_keyframe_now();
        }
    }
}

/// Keeps a viewer's decoder consistent when an encoded frame has to be dropped.
///
/// Every H.264 P frame references the one before it, and a frame dropped before
/// packetisation leaves no gap in the RTP sequence numbers, so the browser
/// neither notices nor asks for a keyframe: it shows a broken or frozen picture
/// until the next periodic IDR, up to a whole GOP later. After a drop the gate
/// therefore holds back every frame until the next keyframe, and tells the
/// caller to request one.
#[derive(Debug, Default)]
pub struct FrameGate {
    awaiting_keyframe: bool,
}

impl FrameGate {
    /// Whether the next frame may be sent. `is_keyframe` is only evaluated
    /// while the gate is waiting for one.
    pub fn admit(&mut self, is_keyframe: impl FnOnce() -> bool) -> bool {
        if self.awaiting_keyframe && is_keyframe() {
            self.awaiting_keyframe = false;
        }
        !self.awaiting_keyframe
    }

    /// Records that an admitted frame could not be sent. Returns whether a
    /// keyframe must be requested now (once per gap).
    pub fn frame_dropped(&mut self) -> bool {
        !std::mem::replace(&mut self.awaiting_keyframe, true)
    }
}

/// Whether an Annex B H.264 access unit is an IDR: the first slice NAL found
/// is type 5. Stops at the first slice, so a P frame costs only its headers.
pub fn contains_h264_idr(data: &[u8]) -> bool {
    for w in data.windows(4) {
        if w[0] == 0 && w[1] == 0 && w[2] == 1 {
            match w[3] & 0x1f {
                5 => return true,
                1 => return false,
                _ => {}
            }
        }
    }
    false
}

/// The profile_idc of the first SPS in an Annex B access unit, if any comes
/// before the first slice.
fn h264_sps_profile_idc(data: &[u8]) -> Option<u8> {
    for (i, w) in data.windows(4).enumerate() {
        if w[0] == 0 && w[1] == 0 && w[2] == 1 {
            match w[3] & 0x1f {
                7 => return data.get(i + 4).copied(),
                1 | 5 => return None,
                _ => {}
            }
        }
    }
    None
}

/// A JPEG encoder pipeline kept across screenshots. mppjpegenc copies each
/// input frame into a dma-heap buffer that is not released when its pipeline is
/// torn down, so building a pipeline per screenshot leaked one raw frame
/// (12 MB at 4K) per call. Rebuilt only when the input caps change or an
/// encode fails.
struct JpegEncoder {
    pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    appsink: gst_app::AppSink,
    caps: gst::Caps,
}

static JPEG_ENCODER: parking_lot::Mutex<Option<JpegEncoder>> = parking_lot::Mutex::new(None);

impl JpegEncoder {
    fn new(caps: &gst::Caps) -> Result<Self> {
        let encoder = gst::ElementFactory::make("mppjpegenc")
            .build()
            .or_else(|_| gst::ElementFactory::make("jpegenc").build())
            .context("No JPEG encoder available (mppjpegenc or jpegenc)")?;

        let pipeline = gst::Pipeline::new();
        let appsrc = gst_app::AppSrc::builder().caps(caps).format(gst::Format::Time).build();
        let videoconvert = gst::ElementFactory::make("videoconvert")
            .build()
            .context("Failed to create videoconvert")?;
        let appsink = gst_app::AppSink::builder().sync(false).build();

        pipeline
            .add_many([appsrc.upcast_ref(), &videoconvert, &encoder, appsink.upcast_ref()])
            .context("Failed to add elements to JPEG pipeline")?;
        gst::Element::link_many([
            appsrc.upcast_ref(),
            &videoconvert,
            &encoder,
            appsink.upcast_ref(),
        ])
        .context("Failed to link JPEG pipeline elements")?;

        pipeline
            .set_state(gst::State::Playing)
            .context("Failed to set JPEG pipeline to PLAYING state")?;
        Ok(Self { pipeline, appsrc, appsink, caps: caps.clone() })
    }

    fn encode(&self, sample: &gst::Sample) -> Result<gst::Sample> {
        self.appsrc.push_sample(sample).map_err(|e| anyhow::anyhow!("push raw frame: {e:?}"))?;
        self.appsink
            .try_pull_sample(gst::ClockTime::from_seconds(5))
            .context("JPEG encode produced no output within 5s")
    }
}

impl Drop for JpegEncoder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

pub fn encode_jpeg(sample: &gst::Sample) -> Result<bytes::Bytes> {
    let caps = sample.caps_owned().context("Raw frame has no caps")?;
    let encoded = {
        let mut slot = JPEG_ENCODER.lock();
        if slot.as_ref().is_none_or(|enc| enc.caps != caps) {
            // Drop the old pipeline before building its replacement.
            *slot = None;
            *slot = Some(JpegEncoder::new(&caps)?);
        }
        let encoded = match slot.as_ref() {
            Some(enc) => enc.encode(sample),
            None => Err(anyhow::anyhow!("JPEG encoder unavailable")),
        };
        if encoded.is_err() {
            // A late output from a failed encode must not answer the next request.
            *slot = None;
        }
        encoded
    };

    let buffer = encoded?.buffer_owned().context("JPEG sample has no buffer")?;
    let mapped = buffer
        .into_mapped_buffer_readable()
        .map_err(|_| anyhow::anyhow!("Failed to map JPEG buffer"))?;
    Ok(bytes::Bytes::from_owner(mapped))
}

pub fn raw_frame_nv12(sample: &gst::Sample) -> Result<gst::Sample> {
    let caps = sample.caps().context("Raw frame has no caps")?;
    let info = gst_video::VideoInfo::from_caps(caps)?;
    if info.format() == gst_video::VideoFormat::Nv12 {
        return Ok(sample.clone());
    }
    let caps = gst_video::VideoCapsBuilder::new()
        .format(gst_video::VideoFormat::Nv12)
        .width(i32::try_from(info.width())?)
        .height(i32::try_from(info.height())?)
        .build();
    gst_video::convert_sample(sample, &caps, Some(gst::ClockTime::from_seconds(2)))
        .context("convert requested desktop snapshot to NV12")
}

pub fn kms_timing_filters(fps: u32, vblank_pacing: bool) -> Result<Vec<gst::Element>> {
    anyhow::ensure!(fps > 0, "KMS frame rate must be positive");
    let mut filters = Vec::new();
    if vblank_pacing {
        // A negotiated rate would make kmssrc wait again after vblank.
        let source_caps = gst::Caps::builder("video/x-raw")
            .any_features()
            .field("framerate", gst::Fraction::new(0, 1))
            .build();
        filters
            .push(gst::ElementFactory::make("capsfilter").property("caps", source_caps).build()?);
    }
    // MPP needs a nominal rate without changing the format or dimensions.
    let encoder_caps = gst::Caps::builder("video/x-raw")
        .field("framerate", gst::Fraction::new(i32::try_from(fps)?, 1))
        .build();
    filters.push(gst::ElementFactory::make("capssetter").property("caps", encoder_caps).build()?);
    Ok(filters)
}
