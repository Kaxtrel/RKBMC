use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use rustkvm::hardware::usb::hid::Hid;

const X: i32 = 0x1234;
const Y: i32 = 0x5678;
const PRESS: [u8; 6] = [1, 1, 0x34, 0x12, 0x78, 0x56];
const RELEASE: [u8; 6] = [1, 0, 0x34, 0x12, 0x78, 0x56];

fn open_fifo(path: &Path) -> File {
    let path_c = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: path_c is a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(path_c.as_ptr(), 0o600) }, 0);
    OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(path).unwrap()
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for HID writer");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn read_report(host: &mut File) -> [u8; 6] {
    let mut report = [0; 6];
    wait_for(|| match host.read(&mut report) {
        Ok(6) => true,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => false,
        result => panic!("unexpected absolute HID read result: {result:?}"),
    });
    report
}

fn new_hid(dir: &Path) -> Hid {
    let [keyboard, absolute, relative] =
        ["hidg0", "hidg1", "hidg2"].map(|file| dir.join(file).to_str().unwrap().to_owned());
    Hid::new(keyboard, absolute, relative).unwrap()
}

#[test]
fn release_uses_the_last_written_position() {
    let dir = tempfile::tempdir().unwrap();
    File::create(dir.path().join("hidg0")).unwrap();
    let mut absolute = open_fifo(&dir.path().join("hidg1"));
    File::create(dir.path().join("hidg2")).unwrap();
    let hid = new_hid(dir.path());

    hid.abs_mouse_report(X, Y, 1).unwrap();
    hid.keyboard_report(0, &[4]).unwrap();
    hid.release_input().unwrap();

    assert_eq!(read_report(&mut absolute), PRESS);
    assert_eq!(read_report(&mut absolute), RELEASE);
    assert_eq!(hid.get_keys_down_state().keys, [0; 6]);
}
