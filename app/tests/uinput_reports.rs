use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;

use evdev::{EventType, InputEvent};
use rustkvm::hardware::uinput::{DesktopInput, InputDevice};

type EventBatches = Vec<Vec<(u16, u16, i32)>>;

#[derive(Clone, Default)]
struct Recorder {
    batches: Rc<RefCell<EventBatches>>,
    fail: Rc<Cell<bool>>,
}

impl InputDevice for Recorder {
    fn emit_events(&mut self, events: &[InputEvent]) -> io::Result<()> {
        self.batches
            .borrow_mut()
            .push(events.iter().map(|e| (e.event_type().0, e.code(), e.value())).collect());
        if self.fail.replace(false) { Err(io::Error::other("partial write")) } else { Ok(()) }
    }
}

fn devices() -> (DesktopInput<Recorder>, Recorder, Recorder, Recorder) {
    let (keyboard, absolute, relative) =
        (Recorder::default(), Recorder::default(), Recorder::default());
    (
        DesktopInput::from_devices(keyboard.clone(), absolute.clone(), relative.clone()),
        keyboard,
        absolute,
        relative,
    )
}

#[test]
fn physical_hid_keys_map_to_linux_input_codes() {
    let (mut input, keyboard, _, _) = devices();
    for (usage, code) in [(0x04, 30), (0x1d, 44), (0x28, 28), (0x4f, 106), (0xe0, 29), (0xe6, 100)]
    {
        input.keypress_report(usage, true).unwrap();
        input.keypress_report(usage, false).unwrap();
        let batches = keyboard.batches.borrow();
        assert_eq!(batches[batches.len() - 2], [(1, code, 1)]);
        assert_eq!(batches[batches.len() - 1], [(1, code, 0)]);
    }
}

#[test]
fn full_reports_press_modifiers_first_release_old_keys_and_suppress_duplicates() {
    let (mut input, keyboard, _, _) = devices();
    input.keyboard_report(2, &[4, 4, 0]).unwrap();
    assert_eq!(keyboard.batches.borrow()[0], [(1, 42, 1), (1, 30, 1)]);
    assert_eq!(input.keys_down(), (2, vec![4]));
    input.keyboard_report(2, &[4]).unwrap();
    assert_eq!(keyboard.batches.borrow().len(), 1);
    input.keyboard_report(0, &[5]).unwrap();
    assert_eq!(keyboard.batches.borrow()[1], [(1, 30, 0), (1, 42, 0), (1, 48, 1)]);
    input.release();
    assert_eq!(keyboard.batches.borrow()[2], [(1, 48, 0)]);
    assert_eq!(input.keys_down(), (0, Vec::new()));
}

#[test]
fn invalid_keys_do_not_release_or_change_previously_held_keys() {
    let (mut input, keyboard, _, _) = devices();
    input.keypress_report(4, true).unwrap();
    assert!(input.keyboard_report(0, &[255]).is_err());
    assert!(input.keypress_report(0, true).is_err());
    assert_eq!(input.keys_down(), (0, vec![4]));
    assert_eq!(keyboard.batches.borrow().len(), 1);
}

#[test]
fn partial_keyboard_write_retains_all_possible_keys_for_disconnect_release() {
    let (mut input, keyboard, _, _) = devices();
    input.keyboard_report(0, &[4]).unwrap();
    keyboard.fail.set(true);
    assert!(input.keyboard_report(1, &[5]).is_err());
    input.release();
    let batches = keyboard.batches.borrow();
    assert_eq!(batches.last().unwrap(), &[(1, 30, 0), (1, 48, 0), (1, 29, 0)]);
}

#[test]
fn absolute_coordinates_are_normalized_and_mode_changes_release_other_mouse() {
    let (mut input, _, absolute, relative) = devices();
    input.abs_mouse_report(-100, 99999, 3).unwrap();
    assert_eq!(absolute.batches.borrow()[0], [(3, 0, 0), (3, 1, 32767), (1, 272, 1), (1, 273, 1)]);
    input.rel_mouse_report(-127, 127, 4).unwrap();
    assert_eq!(absolute.batches.borrow()[1], [(1, 272, 0), (1, 273, 0)]);
    assert_eq!(relative.batches.borrow()[0], [(2, 0, -127), (2, 1, 127), (1, 274, 1)]);
    input.abs_mouse_report(0, 0, 0).unwrap();
    assert_eq!(relative.batches.borrow()[1], [(1, 274, 0)]);
    input.abs_mouse_wheel_report(-3).unwrap();
    assert_eq!(relative.batches.borrow()[2], [(EventType::RELATIVE.0, 8, -3)]);
}

#[test]
fn failed_release_is_retried_and_drop_releases_keys_and_all_buttons() {
    let (mut input, keyboard, absolute, _) = devices();
    input.keyboard_report(0, &[4]).unwrap();
    input.abs_mouse_report(100, 200, 31).unwrap();
    keyboard.fail.set(true);
    absolute.fail.set(true);
    input.release();
    assert_eq!(input.keys_down(), (0, vec![4]));
    drop(input);
    assert_eq!(keyboard.batches.borrow().last().unwrap(), &[(1, 30, 0)]);
    assert_eq!(
        absolute.batches.borrow().last().unwrap(),
        &[(1, 272, 0), (1, 273, 0), (1, 274, 0), (1, 275, 0), (1, 276, 0)]
    );
}
