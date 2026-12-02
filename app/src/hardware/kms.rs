use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::os::fd::{AsFd, BorrowedFd};

use anyhow::{Context, Result, ensure};
use drm::Device as _;
use drm::buffer::{DrmFourcc, DrmModifier};
use drm::control::{Device as _, connector, crtc};

struct Card(File);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for Card {}
impl drm::control::Device for Card {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KmsCapture {
    pub(crate) driver: String,
    pub(crate) bus_id: String,
    pub(crate) connector: u32,
    pub(crate) crtc: crtc::Handle,
    pub(crate) plane: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) refresh: u32,
}

#[derive(Clone)]
pub(crate) struct KmsMonitor {
    pub(crate) capture: KmsCapture,
    pub(crate) device: String,
}

impl KmsMonitor {
    pub(crate) fn mode_changed(&self) -> Result<bool> {
        let card = open_card(&self.device)?;
        let crtc = card.get_crtc(self.capture.crtc)?;
        Ok(crtc.mode().is_none_or(|mode| {
            let (width, height) = mode.size();
            (u32::from(width), u32::from(height), mode.vrefresh())
                != (self.capture.width, self.capture.height, self.capture.refresh)
        }))
    }
}

#[derive(Debug, Clone)]
pub struct PlaneLayout {
    pub framebuffer_size: (u32, u32),
    pub desktop_size: (u32, u32),
    pub crtc_position: (u64, u64),
    pub crtc_size: (u64, u64),
    pub source_position: (u64, u64),
    pub source_size: (u64, u64),
    pub rotation: u64,
    pub linear: bool,
}

impl PlaneLayout {
    pub fn validate(&self) -> Result<()> {
        let (width, height) = self.desktop_size;
        ensure!(width > 0 && height > 0, "desktop has no dimensions");
        ensure!(self.linear, "KMS capture requires a linear framebuffer");
        ensure!(self.rotation == 1, "rotated KMS planes are unsupported");
        ensure!(
            self.framebuffer_size == self.desktop_size,
            "KMS framebuffer does not cover the display"
        );
        ensure!(self.crtc_position == (0, 0), "KMS plane has a display offset");
        ensure!(
            self.crtc_size == (u64::from(width), u64::from(height)),
            "scaled KMS planes are unsupported"
        );
        ensure!(self.source_position == (0, 0), "cropped KMS planes are unsupported");
        ensure!(
            self.source_size == (u64::from(width) << 16, u64::from(height) << 16),
            "KMS source does not match the desktop"
        );
        Ok(())
    }
}

fn open_card(device: &str) -> Result<Card> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(device)
        .map(Card)
        .with_context(|| format!("open DRM device {device}"))
}

pub fn discover(device: &str) -> Result<KmsCapture> {
    // GETFB2 creates GEM handles that close with this fd.
    let card = open_card(device)?;
    let driver = card.get_driver()?.name().to_string_lossy().into_owned();
    ensure!(driver == "rockchip", "KMS desktop capture requires the Rockchip DRM driver");
    let bus_id = card.get_bus_id()?.to_string_lossy().into_owned();
    if bus_id.is_empty() {
        // Platform DRM devices may have no bus ID. drmOpen(driver, NULL) is
        // unambiguous only when exactly one card uses that driver.
        let mut matching = 0;
        for entry in std::fs::read_dir("/dev/dri")? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(number) = name.to_str().and_then(|name| name.strip_prefix("card")) else {
                continue;
            };
            if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            let candidate = Card(OpenOptions::new().read(true).write(true).open(entry.path())?);
            if candidate.get_driver()?.name() == "rockchip" {
                matching += 1;
            }
        }
        ensure!(matching == 1, "DRM bus ID is empty and the Rockchip card is ambiguous");
    }
    card.set_client_capability(drm::ClientCapability::UniversalPlanes, true)?;
    card.set_client_capability(drm::ClientCapability::Atomic, true)?;
    let resources = card.resource_handles()?;
    let mut outputs = Vec::new();
    for &handle in resources.connectors() {
        let connector = card.get_connector(handle, false)?;
        if connector.state() != connector::State::Connected {
            continue;
        }
        let Some(encoder) = connector.current_encoder() else { continue };
        let Some(crtc) = card.get_encoder(encoder)?.crtc() else { continue };
        let crtc_info = card.get_crtc(crtc)?;
        if let Some(mode) = crtc_info.mode() {
            outputs.push((handle, crtc_info, mode));
        }
    }
    ensure!(
        outputs.len() == 1,
        "KMS capture requires exactly one active connected output, found {}",
        outputs.len()
    );
    let (connector, crtc, mode) = &outputs[0];
    ensure!(crtc.position() == (0, 0), "KMS output is offset in the desktop");
    let desktop = (u32::from(mode.size().0), u32::from(mode.size().1));
    let mut planes = Vec::new();
    for handle in card.plane_handles()? {
        let plane = card.get_plane(handle)?;
        let Some(framebuffer) = plane.framebuffer() else { continue };
        if plane.crtc() != Some(crtc.handle()) {
            continue;
        }
        let properties = card.get_properties(handle)?;
        let mut values = BTreeMap::new();
        let (handles, raw_values) = properties.as_props_and_values();
        for (&property, &value) in handles.iter().zip(raw_values) {
            let property = card.get_property(property)?;
            values.insert(property.name().to_string_lossy().into_owned(), value);
        }
        if values.get("type") != Some(&1) {
            continue;
        }
        let property = |name: &str| -> Result<u64> {
            values.get(name).copied().with_context(|| format!("KMS plane has no {name} property"))
        };
        let framebuffer = card.get_planar_framebuffer(framebuffer)?;
        ensure!(
            matches!(framebuffer.pixel_format(), DrmFourcc::Xrgb8888 | DrmFourcc::Argb8888),
            "KMS desktop format is not BGRx/BGRA"
        );
        let layout = PlaneLayout {
            framebuffer_size: framebuffer.size(),
            desktop_size: desktop,
            crtc_position: (property("CRTC_X")?, property("CRTC_Y")?),
            crtc_size: (property("CRTC_W")?, property("CRTC_H")?),
            source_position: (property("SRC_X")?, property("SRC_Y")?),
            source_size: (property("SRC_W")?, property("SRC_H")?),
            rotation: values.get("rotation").copied().unwrap_or(1),
            linear: framebuffer.modifier().is_none_or(|modifier| modifier == DrmModifier::Linear),
        };
        layout.validate()?;
        ensure!(
            framebuffer.pitches()[0] >= desktop.0.saturating_mul(4),
            "KMS framebuffer stride is smaller than its pixel width"
        );
        ensure!(framebuffer.offsets()[0] == 0, "KMS framebuffer has an unsupported offset");
        planes.push(u32::from(handle));
    }
    ensure!(planes.len() == 1, "expected one full desktop primary plane, found {}", planes.len());
    let refresh = mode.vrefresh();
    ensure!(refresh > 0 && refresh <= 240, "unsupported KMS display refresh rate {refresh}");
    Ok(KmsCapture {
        driver,
        bus_id,
        connector: u32::from(*connector),
        crtc: crtc.handle(),
        plane: planes[0],
        width: desktop.0,
        height: desktop.1,
        refresh,
    })
}
