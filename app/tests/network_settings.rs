use rkvm_proto::network::NetworkSettings;
use rustkvm::network::settings::validate_settings;

fn settings() -> NetworkSettings {
    NetworkSettings {
        interface_name: "wlP2p33s0".into(),
        connection_uuid: "dc741a6b-bbb1-4d68-8959-0faddc8e6db5".into(),
        dhcp_enabled: false,
        static_ip: Some("192.168.31.105/24".into()),
        gateway: Some("192.168.31.1".into()),
        dns: vec!["192.168.31.1".into(), "1.1.1.1".into()],
    }
}

#[test]
fn static_ipv4_accepts_prefix_and_multiple_dns_servers() {
    validate_settings(&settings()).expect("valid static IPv4 configuration");
}

#[test]
fn static_ipv4_rejects_missing_or_invalid_prefix() {
    for address in [
        "",
        "192.168.31.105",
        "192.168.31.105/33",
        "192.168.31.105/-1",
        "192.168.31.105/a",
        "::1/64",
        "not-an-ip/24",
    ] {
        let mut settings = settings();
        settings.static_ip = Some(address.into());
        assert!(validate_settings(&settings).is_err(), "{address}");
    }
    let mut settings = settings();
    settings.static_ip = None;
    assert!(validate_settings(&settings).is_err());
}

#[test]
fn static_ipv4_rejects_unusable_host_addresses() {
    for address in [
        "0.0.0.0/24",
        "127.0.0.1/8",
        "169.254.1.2/16",
        "224.0.0.1/24",
        "255.255.255.255/32",
        "192.168.31.0/24",
        "192.168.31.255/24",
    ] {
        let mut settings = settings();
        settings.static_ip = Some(address.into());
        assert!(validate_settings(&settings).is_err(), "{address}");
    }
}

#[test]
fn local_only_and_point_to_point_static_addresses_are_allowed() {
    let mut settings = settings();
    settings.gateway = None;
    settings.dns.clear();
    for address in ["192.168.31.105/24", "192.168.31.0/31", "192.168.31.255/32"] {
        settings.static_ip = Some(address.into());
        validate_settings(&settings).expect("valid local or point-to-point address");
    }
}

#[test]
fn ipv4_gateway_and_dns_are_validated() {
    for gateway in ["wrong", "0.0.0.0", "::1", "224.0.0.1", "192.168.31.105"] {
        let mut settings = settings();
        settings.gateway = Some(gateway.into());
        assert!(validate_settings(&settings).is_err(), "{gateway}");
    }
    for dns in ["wrong", "0.0.0.0", "2001:4860:4860::8888", "224.0.0.1"] {
        let mut settings = settings();
        settings.dns.push(dns.into());
        assert!(validate_settings(&settings).is_err(), "{dns}");
    }
}

#[test]
fn dhcp_does_not_require_static_fields() {
    let mut settings = settings();
    settings.dhcp_enabled = true;
    settings.static_ip = None;
    settings.gateway = None;
    settings.dns.clear();
    validate_settings(&settings).expect("DHCP does not need static values");
}

#[test]
fn connection_identity_is_required_even_for_dhcp() {
    let mut settings = settings();
    settings.dhcp_enabled = true;
    settings.connection_uuid.clear();
    assert!(validate_settings(&settings).is_err());
    settings.connection_uuid = "dc741a6b-bbb1-4d68-8959-0faddc8e6db5".into();
    settings.interface_name.clear();
    assert!(validate_settings(&settings).is_err());
}
