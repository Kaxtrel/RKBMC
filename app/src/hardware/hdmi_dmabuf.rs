use std::collections::HashMap;
use std::fs::File;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use gstreamer as gst;
use gstreamer_allocators as gst_alloc;
use gstreamer_allocators::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use rustix::ioctl::{Opcode, Updater, ioctl, opcode};

const BGR888: i32 = 0x07 << 8;
const NV12: i32 = 0x0a << 8;
const RGB_TO_BT601_LIMITED: i32 = 1 << 3;
const RGA_SUCCESS: i32 = 1;
const OUTPUT_BUFFERS: usize = 4;

#[repr(C)]
struct RgaBuffer {
    virtual_address: *mut libc::c_void,
    physical_address: *mut libc::c_void,
    fd: i32,
    width: i32,
    height: i32,
    width_stride: i32,
    height_stride: i32,
    format: i32,
    color_space_mode: i32,
    global_alpha: i32,
    read_mode: i32,
    color: i32,
    color_key_range: [i32; 2],
    nn: [i32; 6],
    rop_code: i32,
    handle: u32,
}

struct Rga {
    import: unsafe extern "C" fn(RawFd, i32) -> u32,
    release: unsafe extern "C" fn(u32) -> i32,
    wrap: unsafe extern "C" fn(u32, i32, i32, i32, i32, i32) -> RgaBuffer,
    convert: unsafe extern "C" fn(RgaBuffer, RgaBuffer, i32, i32, i32, i32) -> i32,
    _library: libloading::Library,
}

impl Rga {
    fn load() -> Result<Self> {
        // SAFETY: The installed librga implements the IM2D ABI from im2d_buffer.h
        // and im2d_single.h. The Rust layout mirrors rga_buffer_t in im2d_type.h.
        unsafe {
            let library = libloading::Library::new("librga.so.2")?;
            Ok(Self {
                import: *library.get(b"_Z15importbuffer_fdii")?,
                release: *library.get(b"releasebuffer_handle")?,
                wrap: *library.get(b"wrapbuffer_handle_t")?,
                convert: *library.get(b"imcvtcolor_t")?,
                _library: library,
            })
        }
    }

    fn import(self: &Arc<Self>, fd: OwnedFd, len: usize) -> Result<RgaAllocation> {
        let length = i32::try_from(len)?;
        // SAFETY: fd is an owned DMA-BUF and remains open for the imported handle's lifetime.
        let handle = unsafe { (self.import)(fd.as_raw_fd(), length) };
        ensure!(handle != 0, "RGA could not import DMA-BUF of {length} bytes");
        Ok(RgaAllocation { rga: self.clone(), handle, fd })
    }
}

struct RgaAllocation {
    rga: Arc<Rga>,
    handle: u32,
    fd: OwnedFd,
}

impl Drop for RgaAllocation {
    fn drop(&mut self) {
        // SAFETY: This is the only owner of the imported handle.
        unsafe { (self.rga.release)(self.handle) };
    }
}

#[repr(C)]
struct HeapAllocation {
    len: u64,
    fd: u32,
    fd_flags: u32,
    heap_flags: u64,
}

const DMA_HEAP_IOCTL_ALLOC: Opcode = opcode::read_write::<HeapAllocation>(b'H', 0);

fn allocate_dma_buffer(heap: &File, len: usize) -> Result<OwnedFd> {
    let mut allocation = HeapAllocation {
        len: len as u64,
        fd: 0,
        fd_flags: (libc::O_RDWR | libc::O_CLOEXEC) as u32,
        heap_flags: 0,
    };
    // SAFETY: DMA_HEAP_IOCTL_ALLOC writes a new owned DMA-BUF fd into this C layout.
    unsafe {
        ioctl(heap, Updater::<DMA_HEAP_IOCTL_ALLOC, HeapAllocation>::new(&mut allocation))?;
        Ok(OwnedFd::from_raw_fd(allocation.fd as RawFd))
    }
}

struct FramePool {
    output_caps: gst::Caps,
    width: i32,
    height: i32,
    pixels: usize,
    inputs: HashMap<(u64, u64), RgaAllocation>,
    outputs: Vec<Arc<RgaAllocation>>,
}

impl FramePool {
    fn new(caps: &gst::CapsRef, heap: &File, rga: &Arc<Rga>) -> Result<Self> {
        let info = gst_video::VideoInfo::from_caps(caps)?;
        let (width, height) = (i32::try_from(info.width())?, i32::try_from(info.height())?);
        ensure!(
            info.format() == gst_video::VideoFormat::Bgr
                && info.interlace_mode() == gst_video::VideoInterlaceMode::Progressive
                && width > 0
                && width % 16 == 0
                && height > 0
                && height % 16 == 0
                && info.stride() == [width * 3]
                && info.offset() == [0],
            "HDMI DMA-BUF requires aligned, progressive BGR"
        );
        let pixels = usize::try_from(i64::from(width) * i64::from(height))?;
        let output_len = pixels + pixels / 2;
        let outputs = (0..OUTPUT_BUFFERS)
            .map(|_| Ok(Arc::new(rga.import(allocate_dma_buffer(heap, output_len)?, output_len)?)))
            .collect::<Result<_>>()?;
        let mut output_caps = caps.to_owned();
        let output = output_caps.make_mut().structure_mut(0).context("No video caps")?;
        output.set("format", "NV12");
        // Limited range, BT.601 matrix, sRGB transfer and BT.709 primaries.
        output.set("colorimetry", "2:3:7:1");
        output.remove_field("chroma-site");
        tracing::info!(width, height, "using RGA DMA-BUF for HDMI frames");
        Ok(Self { output_caps, width, height, pixels, inputs: HashMap::new(), outputs })
    }

    fn convert(
        &mut self,
        buffer: &gst::BufferRef,
        rga: &Arc<Rga>,
        allocator: &gst_alloc::DmaBufAllocator,
    ) -> Result<Option<gst::Buffer>> {
        let Some(output) = self.outputs.iter().find(|slot| Arc::strong_count(slot) == 1) else {
            return Ok(None);
        };
        ensure!(buffer.n_memory() == 1, "Expected a single HDMI capture buffer");
        if let Some(meta) = buffer.meta::<gst_video::VideoMeta>() {
            ensure!(
                meta.stride() == [self.width * 3] && meta.offset() == [0],
                "Unexpected HDMI stride"
            );
        }
        let memory = buffer
            .peek_memory(0)
            .downcast_memory_ref::<gst_alloc::DmaBufMemory>()
            .context("HDMI buffer is not a DMA-BUF")?;
        ensure!(
            memory.offset() == 0 && memory.size() >= self.pixels * 3,
            "Invalid HDMI DMA-BUF layout"
        );
        // SAFETY: memory keeps the DMA-BUF fd open throughout this call.
        let fd = unsafe { BorrowedFd::borrow_raw(memory.fd()) };
        let stat = rustix::fs::fstat(fd)?;
        let key = (stat.st_dev, stat.st_ino);
        if self.inputs.len() >= 16 && !self.inputs.contains_key(&key) {
            self.inputs.clear();
        }
        let input = match self.inputs.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(rga.import(fd.try_clone_to_owned()?, memory.maxsize())?)
            }
        };
        // SAFETY: Both imported buffers contain the validated layouts. Synchronous
        // conversion finishes reading the V4L2 buffer before appsink releases it.
        let status = unsafe {
            let src =
                (rga.wrap)(input.handle, self.width, self.height, self.width, self.height, BGR888);
            let dst =
                (rga.wrap)(output.handle, self.width, self.height, self.width, self.height, NV12);
            (rga.convert)(src, dst, BGR888, NV12, RGB_TO_BT601_LIMITED, 1)
        };
        ensure!(status == RGA_SUCCESS, "RGA conversion returned {status}");

        // SAFETY: GStreamer borrows this DMA-BUF fd. The weak-ref callback retains
        // the slot until the last reference to this GstMemory is released.
        let memory = unsafe {
            let memory = allocator.alloc_dmabuf_with_flags(
                output.fd.as_raw_fd(),
                self.pixels + self.pixels / 2,
                gst_alloc::FdMemoryFlags::DONT_CLOSE,
            )?;
            gst::ffi::gst_mini_object_weak_ref(
                memory.as_mut_ptr().cast(),
                Some(release_output),
                Arc::into_raw(output.clone()).cast_mut().cast(),
            );
            memory
        };
        let mut out = gst::Buffer::new();
        let out_ref = out.get_mut().context("New NV12 buffer is unexpectedly shared")?;
        out_ref.append_memory(memory);
        out_ref.set_pts(buffer.pts());
        out_ref.set_dts(buffer.dts());
        out_ref.set_duration(buffer.duration());
        out_ref.set_flags(buffer.flags());
        gst_video::VideoMeta::add_full(
            out_ref,
            gst_video::VideoFrameFlags::empty(),
            gst_video::VideoFormat::Nv12,
            self.width as u32,
            self.height as u32,
            &[0, self.pixels],
            &[self.width, self.width],
        )?;
        Ok(Some(out))
    }
}

unsafe extern "C" fn release_output(
    data: gst::glib::ffi::gpointer,
    _: *mut gst::ffi::GstMiniObject,
) {
    // SAFETY: Each GstMemory weak ref owns one Arc created by Arc::into_raw.
    drop(unsafe { Arc::from_raw(data.cast::<RgaAllocation>()) });
}

type FrameState = (Option<gst::Caps>, Option<FramePool>);

pub(crate) struct Bridge {
    pub(crate) sink: gst_app::AppSink,
    pub(crate) source: gst_app::AppSrc,
    state: Arc<parking_lot::Mutex<FrameState>>,
}

impl Bridge {
    pub(crate) fn reset(&self) {
        *self.state.lock() = (None, None);
    }
}

pub(crate) fn bridge(device: &str) -> Result<Option<Bridge>> {
    let node = std::fs::canonicalize(device)?;
    let Some(name) = node.file_name() else { return Ok(None) };
    let sysfs_name = std::path::Path::new("/sys/class/video4linux").join(name).join("name");
    if !std::fs::read_to_string(sysfs_name).is_ok_and(|name| name.trim() == "stream_hdmirx") {
        return Ok(None);
    }

    let rga = Arc::new(Rga::load().context("load Rockchip RGA")?);
    let heap = File::open("/dev/dma_heap/cma").context("open the DMA-BUF CMA heap")?;
    let allocator = gst_alloc::DmaBufAllocator::new();
    let sink = gst_app::AppSink::builder()
        .name("hdmi_dma_sink")
        .async_(false)
        .sync(false)
        .enable_last_sample(false)
        .build();
    let source = gst_app::AppSrc::builder()
        .name("hdmi_dma_src")
        .is_live(true)
        .format(gst::Format::Time)
        .max_bytes(0)
        .max_buffers(1)
        .leaky_type(gst_app::AppLeakyType::Downstream)
        .build();
    let target = source.clone();
    let state = Arc::new(parking_lot::Mutex::new((None, None)));
    let frame_state = state.clone();
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Flushing)?;
                let caps = sample.caps().ok_or(gst::FlowError::NotNegotiated)?;
                let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                let mut state = frame_state.lock();
                let (input_caps, pool) = &mut *state;
                if input_caps.as_deref() != Some(caps) {
                    *pool = None;
                    match FramePool::new(caps, &heap, &rga) {
                        Ok(new_pool) => *pool = Some(new_pool),
                        Err(error) => tracing::debug!(%error, "using GStreamer conversion for this HDMI format"),
                    }
                    *input_caps = Some(caps.to_owned());
                }
                if let Some(active) = pool {
                    match active.convert(buffer, &rga, &allocator) {
                        Ok(Some(buffer)) => {
                            let converted = gst::Sample::builder()
                                .caps(&active.output_caps)
                                .buffer(&buffer)
                                .build();
                            return target.push_sample(&converted);
                        }
                        Ok(None) => return Ok(gst::FlowSuccess::Ok),
                        Err(error) => {
                            tracing::warn!(%error, "falling back to GStreamer HDMI conversion");
                            *pool = None;
                        }
                    }
                }
                target.push_sample(&sample)
            })
            .build(),
    );
    Ok(Some(Bridge { sink, source, state }))
}
