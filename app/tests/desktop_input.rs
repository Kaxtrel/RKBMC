use clap::Parser;
use rustkvm::cli::{Cli, ControlModeArg};

#[test]
fn desktop_mode_uses_explicit_display_and_preserves_hdmi_default() {
    let default = Cli::try_parse_from(["rustkvm_app"]).unwrap();
    assert!(matches!(default.video.control_mode, ControlModeArg::Hdmi));
    let desktop = Cli::try_parse_from([
        "rustkvm_app",
        "--control-mode",
        "desktop",
        "--desktop-display",
        ":7",
    ])
    .unwrap();
    assert!(matches!(desktop.video.control_mode, ControlModeArg::Desktop));
    assert_eq!(desktop.video.desktop_display, ":7");
}
