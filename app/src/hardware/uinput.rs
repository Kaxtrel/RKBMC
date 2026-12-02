use std::collections::BTreeSet;
use std::io;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, PropType,
    RelativeAxisCode, UinputAbsSetup,
};
use tracing::{info, warn};

pub trait InputDevice {
    fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()>;
}

impl InputDevice for VirtualDevice {
    fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
        // evdev appends SYN_REPORT to each batch.
        self.emit(events)
    }
}

pub struct DesktopInput<D: InputDevice = VirtualDevice> {
    keyboard: D,
    absolute: D,
    relative: D,
    keys: BTreeSet<u8>,
    absolute_buttons: u8,
    relative_buttons: u8,
    last_input: Instant,
}

const BUTTONS: [KeyCode; 5] = [
    KeyCode::BTN_LEFT,
    KeyCode::BTN_RIGHT,
    KeyCode::BTN_MIDDLE,
    KeyCode::BTN_SIDE,
    KeyCode::BTN_EXTRA,
];

impl DesktopInput {
    pub(super) fn open() -> Result<Self> {
        let keys = AttributeSet::from_iter((1..=255).filter_map(hid_to_linux_keycode).map(KeyCode));
        let keyboard = VirtualDevice::builder()
            .context("open /dev/uinput for keyboard")?
            .name("RustKVM keyboard")
            .with_keys(&keys)?
            .build()
            .context("create uinput keyboard")?;
        let buttons = AttributeSet::from_iter(BUTTONS);
        let wheel = AttributeSet::from_iter([RelativeAxisCode::REL_WHEEL]);
        let properties = AttributeSet::from_iter([PropType::POINTER]);
        let axis = AbsInfo::new(0, 0, 32767, 0, 0, 0);
        let absolute = VirtualDevice::builder()
            .context("open /dev/uinput for absolute pointer")?
            .name("RustKVM absolute pointer")
            .with_keys(&buttons)?
            .with_properties(&properties)?
            .with_relative_axes(&wheel)?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_X, axis))?
            .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_Y, axis))?
            .build()
            .context("create uinput absolute pointer")?;
        let relative = VirtualDevice::builder()
            .context("open /dev/uinput for relative pointer")?
            .name("RustKVM relative pointer")
            .with_keys(&buttons)?
            .with_relative_axes(&AttributeSet::from_iter([
                RelativeAxisCode::REL_X,
                RelativeAxisCode::REL_Y,
                RelativeAxisCode::REL_WHEEL,
            ]))?
            .build()
            .context("create uinput relative pointer")?;
        info!("Linux desktop input uses uinput keyboard and absolute/relative pointers");
        Ok(Self::from_devices(keyboard, absolute, relative))
    }
}

impl<D: InputDevice> DesktopInput<D> {
    pub fn from_devices(keyboard: D, absolute: D, relative: D) -> Self {
        Self {
            keyboard,
            absolute,
            relative,
            keys: BTreeSet::new(),
            absolute_buttons: 0,
            relative_buttons: 0,
            last_input: Instant::now(),
        }
    }

    pub fn keyboard_report(&mut self, modifier: u8, keys: &[u8]) -> Result<()> {
        let next: BTreeSet<_> = keys
            .iter()
            .copied()
            .filter(|key| *key != 0)
            .chain((0..8).filter(|bit| modifier & (1 << bit) != 0).map(|bit| 0xe0 + bit))
            .collect();
        let mut events = Vec::new();
        for &key in self.keys.difference(&next) {
            events.push(key_event(key, false)?);
        }
        // Modifiers precede ordinary keys, even when they share one report.
        for &key in next.iter().rev().filter(|key| !self.keys.contains(key)) {
            events.push(key_event(key, true)?);
        }
        self.last_input = Instant::now();
        // A failed write can be partial. Retain all possibly pressed keys so
        // release/disconnect can still send their key-up events.
        self.keys.extend(next.iter().copied());
        if !events.is_empty() {
            self.keyboard.emit_events(&events).context("write uinput keyboard report")?;
        }
        self.keys = next;
        Ok(())
    }

    pub fn keypress_report(&mut self, key: u8, pressed: bool) -> Result<()> {
        let event = key_event(key, pressed)?;
        self.last_input = Instant::now();
        self.keys.insert(key);
        self.keyboard.emit_events(&[event]).context("write uinput key")?;
        if !pressed {
            self.keys.remove(&key);
        }
        Ok(())
    }

    pub fn abs_mouse_report(&mut self, x: i32, y: i32, buttons: u8) -> Result<()> {
        self.last_input = Instant::now();
        send_pointer(&mut self.relative, &mut self.relative_buttons, 0, Vec::new())?;
        send_pointer(
            &mut self.absolute,
            &mut self.absolute_buttons,
            buttons,
            vec![
                InputEvent::new(
                    EventType::ABSOLUTE.0,
                    AbsoluteAxisCode::ABS_X.0,
                    x.clamp(0, 32767),
                ),
                InputEvent::new(
                    EventType::ABSOLUTE.0,
                    AbsoluteAxisCode::ABS_Y.0,
                    y.clamp(0, 32767),
                ),
            ],
        )
    }

    pub fn rel_mouse_report(&mut self, dx: i8, dy: i8, buttons: u8) -> Result<()> {
        self.last_input = Instant::now();
        send_pointer(&mut self.absolute, &mut self.absolute_buttons, 0, Vec::new())?;
        send_pointer(
            &mut self.relative,
            &mut self.relative_buttons,
            buttons,
            vec![
                InputEvent::new(EventType::RELATIVE.0, RelativeAxisCode::REL_X.0, i32::from(dx)),
                InputEvent::new(EventType::RELATIVE.0, RelativeAxisCode::REL_Y.0, i32::from(dy)),
            ],
        )
    }

    pub fn abs_mouse_wheel_report(&mut self, delta: i8) -> Result<()> {
        self.last_input = Instant::now();
        self.relative
            .emit_events(&[InputEvent::new(
                EventType::RELATIVE.0,
                RelativeAxisCode::REL_WHEEL.0,
                i32::from(delta),
            )])
            .context("write uinput wheel")
    }

    pub fn release(&mut self) {
        let events: Vec<_> =
            self.keys.iter().filter_map(|key| key_event(*key, false).ok()).collect();
        if !events.is_empty() {
            match self.keyboard.emit_events(&events) {
                Ok(()) => self.keys.clear(),
                Err(error) => warn!(%error, "failed to release uinput keys"),
            }
        }
        for (device, state) in [
            (&mut self.absolute, &mut self.absolute_buttons),
            (&mut self.relative, &mut self.relative_buttons),
        ] {
            if let Err(error) = send_pointer(device, state, 0, Vec::new()) {
                warn!(%error, "failed to release uinput pointer buttons");
            }
        }
    }

    pub fn keys_down(&self) -> (u8, Vec<u8>) {
        let modifier = self
            .keys
            .iter()
            .copied()
            .filter(|key| (0xe0..=0xe7).contains(key))
            .fold(0, |mask, key| mask | (1 << (key - 0xe0)));
        (modifier, self.keys.iter().copied().filter(|key| *key < 0xe0).collect())
    }

    pub(super) fn idle_duration(&self) -> Duration {
        self.last_input.elapsed()
    }
}

impl<D: InputDevice> Drop for DesktopInput<D> {
    fn drop(&mut self) {
        self.release();
    }
}

fn key_event(key: u8, pressed: bool) -> Result<InputEvent> {
    let code =
        hid_to_linux_keycode(key).with_context(|| format!("unsupported desktop HID key {key}"))?;
    Ok(InputEvent::new(EventType::KEY.0, code, i32::from(pressed)))
}

fn send_pointer<D: InputDevice>(
    device: &mut D,
    state: &mut u8,
    next: u8,
    mut events: Vec<InputEvent>,
) -> Result<()> {
    let next = next & 0x1f;
    for (bit, button) in BUTTONS.iter().enumerate() {
        if (*state ^ next) & (1 << bit) != 0 {
            events.push(InputEvent::new(
                EventType::KEY.0,
                button.0,
                i32::from(next & (1 << bit) != 0),
            ));
        }
    }
    *state |= next;
    if !events.is_empty() {
        device.emit_events(&events).context("write uinput pointer report")?;
    }
    *state = next;
    Ok(())
}

fn hid_to_linux_keycode(usage: u8) -> Option<u16> {
    let evdev = match usage {
        0x04..=0x1d => [
            30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47,
            17, 45, 21, 44,
        ][usize::from(usage - 4)],
        0x1e..=0x26 => u16::from(usage - 0x1e) + 2,
        0x27 => 11,
        0x28..=0x39 => [28, 1, 14, 15, 57, 12, 13, 26, 27, 43, 43, 39, 40, 41, 51, 52, 53, 58]
            [usize::from(usage - 0x28)],
        0x3a..=0x43 => u16::from(usage - 0x3a) + 59,
        0x44 => 87,
        0x45 => 88,
        0x46..=0x53 => [99, 70, 119, 110, 102, 104, 111, 107, 109, 106, 105, 108, 103, 69]
            [usize::from(usage - 0x46)],
        0x54..=0x67 => {
            [98, 55, 74, 78, 96, 79, 80, 81, 75, 76, 77, 71, 72, 73, 82, 83, 86, 127, 116, 117]
                [usize::from(usage - 0x54)]
        }
        0x68..=0x73 => u16::from(usage - 0x68) + 183,
        0xe0..=0xe7 => [29, 42, 56, 125, 97, 54, 100, 126][usize::from(usage - 0xe0)],
        _ => return None,
    };
    Some(evdev)
}
