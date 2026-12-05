use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::{Result, ensure};
use parking_lot::{Mutex, RwLock};
use rkbmc_proto::remote::ControlMode;

use super::uinput::DesktopInput;
use super::usb;

pub(crate) enum InputTarget {
    Usb,
    Desktop(Mutex<DesktopInput>),
}

static TARGET: LazyLock<RwLock<Option<Arc<InputTarget>>>> =
    LazyLock::new(|| RwLock::new(Some(Arc::new(InputTarget::Usb))));

pub(crate) fn target() -> Result<Arc<InputTarget>> {
    TARGET.read().clone().ok_or_else(|| anyhow::anyhow!("input target unavailable"))
}

pub(crate) fn prepare(mode: ControlMode) -> Result<Arc<InputTarget>> {
    Ok(Arc::new(match mode {
        ControlMode::Hdmi => InputTarget::Usb,
        ControlMode::Desktop => InputTarget::Desktop(Mutex::new(DesktopInput::open()?)),
    }))
}

pub(crate) fn replace(next: Option<Arc<InputTarget>>) -> Option<Arc<InputTarget>> {
    std::mem::replace(&mut *TARGET.write(), next)
}

pub(crate) fn release_current() {
    if let Some(target) = TARGET.read().as_deref() {
        target.release();
    }
}

pub(crate) fn is_prepared(mode: ControlMode) -> bool {
    matches!(
        (mode, TARGET.read().as_deref()),
        (ControlMode::Hdmi, Some(InputTarget::Usb))
            | (ControlMode::Desktop, Some(InputTarget::Desktop(_)))
    )
}

impl InputTarget {
    pub(crate) fn keyboard_report(&self, modifier: u8, keys: &[u8]) -> Result<()> {
        self.send(
            |usb| usb.keyboard_report(modifier, keys),
            |input| input.keyboard_report(modifier, keys),
        )
    }

    pub(crate) fn keypress_report(&self, key: u8, press: bool) -> Result<()> {
        self.send(|usb| usb.keypress_report(key, press), |input| input.keypress_report(key, press))
    }

    pub(crate) fn abs_mouse_report(&self, x: i32, y: i32, buttons: u8) -> Result<()> {
        self.send(
            |usb| usb.abs_mouse_report(x, y, buttons),
            |input| input.abs_mouse_report(x, y, buttons),
        )
    }

    pub(crate) fn rel_mouse_report(&self, dx: i8, dy: i8, buttons: u8) -> Result<()> {
        self.send(
            |usb| usb.rel_mouse_report(dx, dy, buttons),
            |input| input.rel_mouse_report(dx, dy, buttons),
        )
    }

    pub(crate) fn abs_mouse_wheel_report(&self, delta: i8) -> Result<()> {
        self.send(
            |usb| usb.abs_mouse_wheel_report(delta),
            |input| input.abs_mouse_wheel_report(delta),
        )
    }

    fn send(
        &self,
        usb: impl FnOnce(&usb::hid::Hid) -> Result<()>,
        desktop: impl FnOnce(&mut DesktopInput) -> Result<()>,
    ) -> Result<()> {
        // A macro or click can span a mode switch. Hold the read guard until
        // its report has been sent so it cannot arrive after the release.
        let current = TARGET.read();
        ensure!(
            current.as_deref().is_some_and(|active| std::ptr::eq(self, active)),
            "control target changed"
        );
        match self {
            Self::Desktop(input) => desktop(&mut input.lock()),
            Self::Usb => usb(usb_hid()?.as_ref()),
        }
    }

    pub(crate) fn release(&self) {
        match self {
            Self::Desktop(input) => input.lock().release(),
            Self::Usb => {
                if let Ok(hid) = usb_hid()
                    && let Err(error) = hid.release_input()
                {
                    tracing::warn!(%error, "failed to release USB input");
                }
            }
        }
    }

    pub(crate) fn keys_down(&self) -> (u8, Vec<u8>) {
        match self {
            Self::Desktop(input) => input.lock().keys_down(),
            Self::Usb => usb_hid()
                .map(|hid| {
                    let state = hid.get_keys_down_state();
                    (state.modifier, state.keys.to_vec())
                })
                .unwrap_or_else(|_| (0, vec![0; 6])),
        }
    }

    pub(crate) fn idle_duration(&self) -> Duration {
        match self {
            Self::Desktop(input) => input.lock().idle_duration(),
            Self::Usb => usb_hid()
                .map(|hid| hid.get_last_user_input_time().elapsed())
                .unwrap_or(Duration::ZERO),
        }
    }
}

fn usb_hid() -> Result<Arc<usb::hid::Hid>> {
    let manager =
        usb::get_usb_manager().ok_or_else(|| anyhow::anyhow!("USB HID not initialized"))?;
    Ok(manager.read().hid())
}
