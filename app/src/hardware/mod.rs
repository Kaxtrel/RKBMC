pub mod block_device;
pub(crate) mod desktop;
pub mod display;
pub mod edid;
pub(crate) mod hdmi_dmabuf;
pub mod hw;
pub(crate) mod input;
pub mod jiggler;
pub mod kms;
pub mod native;
pub mod tuning;
pub mod uinput;
pub mod usb;
pub mod v4l2;

static HDMI_HARDWARE: std::sync::OnceLock<()> = std::sync::OnceLock::new();

pub(crate) fn init_hdmi_hardware() {
    let _ = usb::init_usb();
    HDMI_HARDWARE.get_or_init(|| {
        hw::start_watchdog();
        if let Err(error) = native::socket::init_ctrl_socket() {
            tracing::warn!(%error, "failed to initialize ctrl socket");
        }
        display::init_display();
    });
}
