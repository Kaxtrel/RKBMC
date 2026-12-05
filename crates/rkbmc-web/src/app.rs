use std::cell::Cell;
use std::rc::Rc;

use gloo_timers::callback::Timeout;
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rkbmc_proto::jsonrpc::{EVENT_VIDEO_INPUT_STATE, VIDEO_ERROR_NO_SIGNAL};
use rkbmc_proto::remote::ControlMode;
use serde_json::{Value, json};

use crate::hid::{MouseMode, Session};
use crate::net::{peer, rest};
use crate::rpc::RpcClient;
use crate::shell::Titlebar;
use crate::ui::{Button, Callout, Field, Icon, IconButton, IconName, Variant};

#[derive(Clone, Copy, Default, PartialEq)]
struct VideoInfo {
    /// The receiver has a signal and the capture format is known.
    ready: bool,
    /// The receiver detects no HDMI signal: the host sends no picture.
    no_signal: bool,
    width: u32,
    height: u32,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Leds {
    num: bool,
    caps: bool,
}

#[component]
pub fn App() -> impl IntoView {
    let i = crate::i18n::provide();
    let theme = crate::theme::provide();
    let video_ref = NodeRef::<html::Video>::new();
    let audio_ref = NodeRef::<html::Audio>::new();

    let checking = RwSignal::new(true);
    // Set once the page knows no sign-in is needed; an effect below connects.
    let connect_on_load = RwSignal::new(false);
    let is_setup = RwSignal::new(true);
    let needs_login = RwSignal::new(false);
    let no_password = RwSignal::new(false);
    let conn_state = RwSignal::new("idle".to_string());
    let error = RwSignal::new(Option::<String>::None);
    crate::util::set_error_sink(error);
    let password = RwSignal::new(String::new());

    let setup_mode = RwSignal::new("noPassword".to_string());
    let setup_pw = RwSignal::new(String::new());

    let video_info = RwSignal::new(VideoInfo::default());
    let control_mode = RwSignal::new(None::<ControlMode>);
    let switching = RwSignal::new(false);
    let switch_error = RwSignal::new(None::<String>);
    let leds = RwSignal::new(Leds::default());
    let audio_on = RwSignal::new(false);
    let quality = RwSignal::new(1.0_f64);
    let mouse_relative = RwSignal::new(false);

    let show_settings = RwSignal::new(false);
    let settings_nav = crate::settings_nav::SettingsNav::new();
    let show_terminal = RwSignal::new(false);
    // Focus mode hides the titlebar; `peek` slides the titlebar
    // back in as an overlay while the pointer is on it.
    let focus_mode = RwSignal::new(false);
    let peek = RwSignal::new(false);
    let ocr_view = RwSignal::new(Option::<crate::ocr::OcrView>::None);
    // Whether a read has finished in this page, i.e. the models are loaded.
    let ocr_loaded = RwSignal::new(false);

    let rpc_store = StoredValue::new_local(None::<Rc<RpcClient>>);
    let peer_store = StoredValue::new_local(None::<Rc<peer::Peer>>);
    let mouse_mode = StoredValue::new_local(Rc::new(Cell::new(false)) as MouseMode);
    let hid_session = StoredValue::new_local(Session::default());
    let hid_attached = StoredValue::new_local(false);
    let conn_gen = StoredValue::new_local(Rc::new(Cell::new(0_u64)));
    // Set when the device reports that a newer browser took the session.
    let taken_over = RwSignal::new(false);
    // Automatic reconnect attempt in progress (1-based), 0 when idle.
    let reconnecting = RwSignal::new(0_u32);
    let retry_timer = StoredValue::new_local(None::<Timeout>);
    // When the current session came up (ms since epoch) and how many sessions
    // in a row were lost within SHORT_SESSION_MS of coming up.
    let connected_at = StoredValue::new_local(0.0_f64);
    let quick_drops = StoredValue::new_local(0_u32);

    Effect::new(move |_| {
        spawn_local(async move {
            let setup_done = rest::is_setup().await;
            is_setup.set(setup_done);
            if setup_done {
                needs_login.set(rest::auth_required().await);
                no_password.set(rest::no_password().await);
            }
            checking.set(false);
            // Nothing to choose on the connect card: go straight to the screen.
            if setup_done && !needs_login.get_untracked() {
                connect_on_load.set(true);
            }
        });
    });

    let do_setup = move |_| {
        error.set(None);
        let mode = setup_mode.get();
        let pw = (mode == "password").then(|| setup_pw.get());
        spawn_local(async move {
            match rest::setup(&mode, pw.as_deref()).await {
                Ok(()) => {
                    is_setup.set(true);
                    needs_login.set(rest::auth_required().await);
                    no_password.set(rest::no_password().await);
                    if !needs_login.get_untracked() {
                        connect_on_load.set(true);
                    }
                }
                Err(e) => error.set(Some(e)),
            }
        });
    };

    let do_login = move |_| {
        error.set(None);
        let pw = password.get();
        spawn_local(async move {
            match rest::login_local(&pw).await {
                Ok(()) => {
                    needs_login.set(false);
                    connect_on_load.set(true);
                }
                Err(e) => error.set(Some(e)),
            }
        });
    };

    let connect = move || {
        // A second click before the button re-renders as disabled would open a
        // second session and get the first one kicked by the device.
        if conn_state.get_untracked() == "connecting" {
            return;
        }
        error.set(None);
        taken_over.set(false);
        conn_state.set("connecting".to_string());
        spawn_local(async move {
            let (Some(video), Some(audio)) = (video_ref.get_untracked(), audio_ref.get_untracked())
            else {
                error.set(Some(
                    i.t_now("页面未就绪，请刷新", "Page not ready: reload it").to_string(),
                ));
                conn_state.set("error".to_string());
                return;
            };
            match peer::connect(&video, &audio).await {
                Ok(peer) => {
                    let peer = Rc::new(peer);
                    let client = RpcClient::new(peer.rpc.clone());

                    client.on_event(move |method, params| {
                        match (method.as_str(), params) {
                            (EVENT_VIDEO_INPUT_STATE, Some(params)) => {
                                video_info.set(parse_video(&params));
                            }
                            ("keyboardLedState", Some(params)) => leds.set(parse_leds(&params)),
                            // Keep reconnect from fighting a newer viewer that took over.
                            ("otherSessionConnected", _) => taken_over.set(true),
                            _ => {}
                        }
                    });

                    rpc_store.set_value(Some(client.clone()));
                    peer_store.set_value(Some(peer.clone()));
                    crate::hid::init_channels(&peer);
                    *hid_session.get_value().borrow_mut() = Some((peer.clone(), client.clone()));
                    if !hid_attached.get_value() {
                        crate::hid::attach(
                            video.clone(),
                            hid_session.get_value(),
                            mouse_mode.get_value(),
                        );
                        hid_attached.set_value(true);
                    }
                    conn_state.set("connected".to_string());
                    connected_at.set_value(js_sys::Date::now());

                    let generation = conn_gen.get_value();
                    let this_gen = generation.get() + 1;
                    generation.set(this_gen);
                    {
                        let peer = peer.clone();
                        spawn_local(async move {
                            let reason = peer::watch(&peer, || generation.get() != this_gen).await;
                            let Some(reason) = reason else { return };
                            hid_session.get_value().borrow_mut().take();
                            rpc_store.set_value(None);
                            peer_store.set_value(None);
                            peer.close();
                            video_info.set(VideoInfo::default());
                            control_mode.set(None);
                            switching.set(false);
                            switch_error.set(None);
                            show_settings.set(false);
                            show_terminal.set(false);
                            if taken_over.get_untracked() {
                                error.set(Some(
                                    i.t_now(
                                        "这台设备已在另一个浏览器窗口中打开，这里已断开。",
                                        "The device was opened in another browser window, so this one disconnected.",
                                    )
                                    .to_string(),
                                ));
                            } else {
                                error.set(Some(reason));
                                // Usually the device restarted or the network
                                // blinked: try again on our own. A session
                                // that keeps dropping right after it comes up
                                // is likely being taken by another client
                                // whose notice got lost; stop after a few so
                                // two pages never kick each other forever.
                                let short = js_sys::Date::now() - connected_at.get_value()
                                    < SHORT_SESSION_MS;
                                let drops = if short { quick_drops.get_value() + 1 } else { 0 };
                                quick_drops.set_value(drops);
                                if drops < MAX_QUICK_DROPS {
                                    reconnecting.set(1);
                                }
                            }
                            conn_state.set("lost".to_string());
                        });
                    }

                    spawn_local(async move {
                        if let Ok(value) = client.call("getControlMode", Value::Null).await
                            && let Ok(mode) = serde_json::from_value(value)
                            && rpc_store
                                .get_value()
                                .is_some_and(|active| Rc::ptr_eq(&active, &client))
                        {
                            control_mode.set(Some(mode));
                        }
                        if let Ok(v) = client.call("getVideoState", Value::Null).await {
                            video_info.set(parse_video(&v));
                        }
                        // LED changes arrive as events; fetch the current state so
                        // the indicators are right before the next host change.
                        if let Ok(v) = client.call("getKeyboardLedState", Value::Null).await {
                            leds.set(parse_leds(&v));
                        }
                        if let Ok(v) = client.call("getAudioConfig", Value::Null).await {
                            let enabled =
                                v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                            audio_on.set(enabled);
                            let interacted = web_sys::window().is_some_and(|window| {
                                window.navigator().user_activation().has_been_active()
                            });
                            audio.set_muted(!(enabled && interacted));
                            peer::play_media(&audio);
                        }
                        if let Ok(v) = client.call("getStreamQualityFactor", Value::Null).await
                            && let Some(f) = v.as_f64()
                        {
                            quality.set(f);
                        }
                    });
                }
                Err(e) => {
                    error.set(Some(e));
                    conn_state.set("error".to_string());
                }
            }
        });
    };

    let do_connect = move |_| {
        retry_timer.set_value(None);
        reconnecting.set(0);
        quick_drops.set_value(0);
        connect();
    };

    Effect::new(move |_| {
        if connect_on_load.get() {
            connect_on_load.set(false);
            connect();
        }
    });

    // Automatic reconnect after a lost connection: a few quick tries, then
    // every few seconds for about two minutes (a device restart takes ~10 s,
    // a reboot ~30 s). Stops on success, on a manual click and on takeover.
    Effect::new(move |_| {
        let state = conn_state.get();
        let attempt = reconnecting.get_untracked();
        if state == "connected" {
            reconnecting.set(0);
            return;
        }
        if attempt == 0 || !(state == "lost" || state == "error") {
            return;
        }
        if attempt > RECONNECT_TRIES {
            reconnecting.set(0);
            return;
        }
        let delay = (attempt.min(5) * 1000).max(1000);
        retry_timer.set_value(Some(Timeout::new(delay, move || {
            if reconnecting.get_untracked() == attempt {
                reconnecting.set(attempt + 1);
                connect();
            }
        })));
    });

    let toggle_audio = move |_| {
        let Some(client) = rpc_store.get_value() else { return };
        let next = !audio_on.get();
        let audio = audio_ref.get_untracked();
        if let Some(audio) = &audio {
            // Start playback within the user gesture, before awaiting RPC.
            audio.set_muted(!next);
            peer::play_media(audio);
        }
        spawn_local(async move {
            match client.call("setAudioConfig", json!({ "params": { "enabled": next } })).await {
                Ok(res) => {
                    let enabled = res.get("enabled").and_then(Value::as_bool).unwrap_or(next);
                    audio_on.set(enabled);
                    if let Some(audio) = audio {
                        audio.set_muted(!enabled);
                        peer::play_media(&audio);
                    }
                }
                Err(e) => {
                    if let Some(audio) = audio {
                        audio.set_muted(!audio_on.get_untracked());
                    }
                    error.set(Some(e.to_string()));
                }
            }
        });
    };

    let adjust_quality = move |delta: f64| {
        let Some(client) = rpc_store.get_value() else { return };
        let current = quality.get_untracked();
        let target = ((current + delta).clamp(0.1, 1.0) * 10.0).round() / 10.0;
        if (target - current).abs() < 0.01 {
            return;
        }
        spawn_local(async move {
            match client.call("setStreamQualityFactor", json!({ "factor": target })).await {
                Ok(_) => quality.set(target),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };
    let wake_host = move |_| {
        let Some(client) = rpc_store.get_value() else { return };
        spawn_local(async move {
            if let Err(e) = client.call("wakeHost", Value::Null).await {
                error.set(Some(e.to_string()));
            }
        });
    };
    let quality_up = move |_| adjust_quality(0.1);
    let quality_down = move |_| adjust_quality(-0.1);

    let set_relative_mouse = Callback::new(move |next: bool| {
        if !next {
            mouse_relative.set(false);
            mouse_mode.get_value().set(false);
            if let Some(document) = web_sys::window().and_then(|window| window.document()) {
                document.exit_pointer_lock();
            }
            return;
        }
        let Some(client) = rpc_store.get_value() else { return };
        let mode = control_mode.get_untracked();
        spawn_local(async move {
            let available = if mode == Some(ControlMode::Desktop) {
                Ok(true)
            } else {
                client.call("getUsbDevices", Value::Null).await.map(|devices| {
                    devices.get("relative_mouse").and_then(Value::as_bool) == Some(true)
                })
            };
            if switching.get_untracked()
                || control_mode.get_untracked() != mode
                || !rpc_store.get_value().is_some_and(|active| Rc::ptr_eq(&active, &client))
            {
                return;
            }
            match available {
                Ok(true) => {
                    error.set(None);
                    mouse_relative.set(true);
                    mouse_mode.get_value().set(true);
                }
                Ok(false) => error.set(Some(
                    i.t_now("USB 相对鼠标不可用", "USB relative mouse is unavailable").to_string(),
                )),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    });

    let send_cad = move |_| {
        if let Some(p) = peer_store.get_value() {
            crate::hid::send_key_combo(&p, 0x05, &[0x4c]);
        }
    };

    let go_fullscreen = move |_| {
        spawn_local(async move {
            if let Err(e) = crate::util::toggle_fullscreen().await {
                error.set(Some(e));
            }
        });
    };

    let ocr_copy_msg = RwSignal::new(String::new());
    let do_ocr = move |_| {
        let Some(client) = rpc_store.get_value() else { return };
        if ocr_view.get_untracked().is_some_and(|v| v.is_busy()) {
            return;
        }
        ocr_copy_msg.set(String::new());
        ocr_view.set(Some(crate::ocr::OcrView::Reading { first: !ocr_loaded.get_untracked() }));
        spawn_local(async move {
            let view = crate::ocr::recognize(&client).await;
            if matches!(view, crate::ocr::OcrView::Done { .. }) {
                ocr_loaded.set(true);
            }
            // The dialog may have been closed while the device was reading.
            if ocr_view.get_untracked().is_some() {
                ocr_view.set(Some(view));
            }
        });
    };

    let ocr_ref = NodeRef::<html::Div>::new();
    // Take focus when the dialog opens so Esc reaches it, not the host.
    Effect::new(move |_| {
        if let Some(el) = ocr_ref.get() {
            let _ = el.focus();
        }
    });
    let copy_ocr = move |_| {
        let Some(text) = ocr_view.get_untracked().and_then(|v| v.text().map(str::to_string)) else {
            return;
        };
        spawn_local(async move {
            ocr_copy_msg.set(match crate::util::copy_text(&text).await {
                Ok(()) => i.t_now("已复制", "Copied").to_string(),
                Err(e) => e,
            });
        });
    };

    // Toast errors are transient: clear each one after a few seconds unless a
    // newer error replaced it. Errors shown on the Connect card stay put.
    let error_timer = StoredValue::new_local(None::<Timeout>);
    Effect::new(move |_| {
        let Some(msg) = error.get() else { return };
        if conn_state.get_untracked() != "connected" {
            return;
        }
        error_timer.set_value(Some(Timeout::new(6000, move || {
            if error.get_untracked().as_deref() == Some(msg.as_str())
                && conn_state.get_untracked() == "connected"
            {
                error.set(None);
            }
        })));
    });

    let hide_timer = StoredValue::new_local(None::<Timeout>);
    let cancel_hide = move |_| hide_timer.set_value(None);
    let schedule_hide = move |_| {
        hide_timer.set_value(Some(Timeout::new(600, move || peek.set(false))));
    };

    let connected = Signal::derive(move || conn_state.get() == "connected");
    let open_shell = Callback::new(move |()| {
        if switching.get_untracked() || show_terminal.get_untracked() {
            return;
        }
        set_relative_mouse.run(false);
        hid_session.get_value().borrow_mut().take();
        if let Some(audio) = audio_ref.get_untracked() {
            audio.set_muted(true);
        }
        show_settings.set(false);
        show_terminal.set(true);
    });
    let resume_video = Callback::new(move |()| {
        show_terminal.set(false);
        if let (Some(peer), Some(client)) = (peer_store.get_value(), rpc_store.get_value()) {
            *hid_session.get_value().borrow_mut() = Some((peer, client));
        }
        if let Some(video) = video_ref.get_untracked() {
            peer::play_media(&video);
            let _ = video.focus();
        }
        if let Some(audio) = audio_ref.get_untracked() {
            audio.set_muted(!audio_on.get_untracked());
            peer::play_media(&audio);
        }
    });
    let set_target = Callback::new(move |requested: ControlMode| {
        let previous = control_mode.get_untracked();
        if switching.get_untracked()
            || (previous == Some(requested) && !show_terminal.get_untracked())
        {
            return;
        }
        let Some(client) = rpc_store.get_value() else { return };
        switching.set(true);
        switch_error.set(None);
        spawn_local(async move {
            let result = client.call_with("setControlMode", json!(requested), 15_000, 1).await;
            let mode = if result.is_ok() {
                Some(requested)
            } else {
                client
                    .call("getControlMode", Value::Null)
                    .await
                    .ok()
                    .and_then(|value| serde_json::from_value(value).ok())
                    .or(previous)
            };
            if !rpc_store.get_value().is_some_and(|active| Rc::ptr_eq(&active, &client)) {
                return;
            }
            if mode != previous {
                set_relative_mouse.run(false);
            }
            control_mode.set(mode);
            if result.is_ok() {
                resume_video.run(());
            }
            if let Err(failure) = result {
                let message = failure.to_string();
                if !show_settings.get_untracked() {
                    error.set(Some(message.clone()));
                }
                switch_error.set(Some(message));
            }
            switching.set(false);
        });
    });
    let status = Signal::derive(move || match conn_state.get().as_str() {
        "connected" => (i.t("已连接", "Connected"), "on"),
        "connecting" => (i.t("连接中…", "Connecting…"), "warn"),
        _ if reconnecting.get() > 0 => (i.t("正在重新连接…", "Reconnecting…"), "warn"),
        "lost" => (i.t("连接已断开", "Disconnected"), "warn"),
        "error" => (i.t("连接失败", "Connection failed"), ""),
        _ => (i.t("未连接", "Not connected"), ""),
    });
    let chip = Signal::derive(move || {
        connected.get().then(|| {
            if switching.get() {
                return i.t("正在切换…", "Switching…").to_string();
            }
            if show_terminal.get() {
                return "root".to_string();
            }
            let v = video_info.get();
            if v.ready && v.width > 0 {
                format!("{}×{}", v.width, v.height)
            } else {
                i.t("无信号", "No signal").to_string()
            }
        })
    });
    let host = StoredValue::new(
        web_sys::window().and_then(|w| w.location().host().ok()).unwrap_or_default(),
    );

    view! {
        <div class="app" class:focus=move || focus_mode.get()>
            <main class="main">
                <Show when=move || focus_mode.get()>
                    <button
                        type="button"
                        class="focus-handle"
                        title=move || i.t("显示工具栏", "Show toolbar")
                        on:click=move |_| peek.update(|p| *p = !*p)
                        on:mouseenter=cancel_hide
                        on:mouseleave=schedule_hide
                    ></button>
                </Show>
                <Titlebar
                    connected=connected
                    status=status
                    show_settings=show_settings
                    mode=control_mode
                    shell=show_terminal
                    switching=switching
                    on_target_change=set_target
                    on_shell=open_shell
                    chip=chip
                    peek=peek
                    on:mouseenter=cancel_hide
                    on:mouseleave=schedule_hide
                >
                    <Show when=move || connected.get()>
                        <Show when=move || !show_terminal.get()>
                        <span class="tb-leds">
                            <span class="badge" class:on=move || leds.get().num title="Num Lock">
                                "NUM"
                            </span>
                            <span class="badge" class:on=move || leds.get().caps title="Caps Lock">
                                "CAPS"
                            </span>
                        </span>
                        <span class="vsep"></span>
                        <span class="tb-quality">
                            <IconButton
                                icon=IconName::Minus
                                small=true
                                label=Signal::derive(move || i.t("降低画质", "Lower stream quality"))
                                disabled=Signal::derive(move || quality.get() <= 0.15)
                                on:click=quality_down
                            />
                            <span title=move || i.t("画质：降低可减少带宽", "Stream quality: lower it to save bandwidth")>
                                {move || format!("{} {:.0}%", i.t("画质", "Quality"), quality.get() * 100.0)}
                            </span>
                            <IconButton
                                icon=IconName::Plus
                                small=true
                                label=Signal::derive(move || i.t("提高画质", "Raise stream quality"))
                                disabled=Signal::derive(move || quality.get() >= 0.95)
                                on:click=quality_up
                            />
                        </span>
                        <IconButton
                            icon=Signal::derive(move || {
                                if audio_on.get() { IconName::Volume } else { IconName::VolumeOff }
                            })
                            label=Signal::derive(move || {
                                if audio_on.get() {
                                    i.t("关闭声音", "Mute device audio")
                                } else {
                                    i.t("打开声音", "Play device audio")
                                }
                            })
                            active=Signal::derive(move || audio_on.get())
                            on:click=toggle_audio
                        />
                        <span class="vsep"></span>
                        <Button
                            variant=Variant::Ghost
                            small=true
                            title=Signal::derive(move || i.t("向被控电脑发送 Ctrl+Alt+Del", "Send Ctrl+Alt+Del to the host"))
                            on:click=send_cad
                        >
                            "Ctrl+Alt+Del"
                        </Button>
                        <IconButton
                            icon=IconName::ScanText
                            label=Signal::derive(move || {
                                i.t("识别屏幕文字（OCR）", "Copy text from screen (OCR)")
                            })
                            on:click=do_ocr
                        />
                        <span class="vsep"></span>
                        </Show>
                        <IconButton
                            icon=IconName::Focus
                            label=Signal::derive(move || {
                                if focus_mode.get() {
                                    i.t("退出专注模式", "Exit focus mode")
                                } else {
                                    i.t("专注模式：隐藏工具栏", "Focus mode: hide toolbar")
                                }
                            })
                            active=Signal::derive(move || focus_mode.get())
                            on:click=move |_| {
                                focus_mode.update(|f| *f = !*f);
                                peek.set(false);
                            }
                        />
                        <IconButton
                            icon=IconName::Maximize
                            label=Signal::derive(move || i.t("全屏", "Fullscreen"))
                            on:click=go_fullscreen
                        />
                    </Show>
                </Titlebar>

                <div class="stage">
                    <video
                        id="kvm-video"
                        class:local-cursor=move || control_mode.get() == Some(ControlMode::Desktop) && !mouse_relative.get()
                        node_ref=video_ref
                        autoplay=true
                        playsinline=true
                        muted=true
                        tabindex="-1"
                        on:mousedown=move |_| {
                            peek.set(false);
                            // The HID handler cancels mousedown, which also
                            // cancels the focus move; take focus here so a
                            // toolbar button clicked earlier stops owning keys.
                            if let Some(v) = video_ref.get_untracked() {
                                let _ = v.focus();
                                if connected.get_untracked() {
                                    if audio_on.get_untracked()
                                        && let Some(audio) = audio_ref.get_untracked()
                                    {
                                        audio.set_muted(false);
                                        peer::play_media(&audio);
                                    }
                                    peer::play_media(&v);
                                }
                            }
                        }
                    ></video>
                    <audio id="kvm-audio" node_ref=audio_ref autoplay=true muted=true></audio>

                    <Show when=move || connected.get() && !show_terminal.get() && video_info.get().no_signal>
                        <div class="stage-notice">
                            <div class="card" role="status">
                                <h1 class="card-title">{move || i.t("没有画面", "No picture")}</h1>
                                <p class="card-sub">
                                    {move || i.t(
                                        "被控电脑没有通过 HDMI 输出画面：它可能已休眠、关机，或把画面输出到了别的显示器。键盘和鼠标仍然可用。",
                                        "The controlled computer is not sending a picture over HDMI: it may be asleep, off, or showing its screen on another display. Keyboard and mouse still work.",
                                    )}
                                </p>
                                <Button variant=Variant::Secondary block=true on:click=wake_host>
                                    {move || i.t("唤醒电脑", "Wake computer")}
                                </Button>
                            </div>
                        </div>
                    </Show>

                    <Show when=move || connected.get() && error.get().is_some()>
                        <div class="toast" role="status">
                            <Icon name=IconName::Alert/>
                            <span title=move || error.get().unwrap_or_default()>
                                {move || error.get().unwrap_or_default()}
                            </span>
                            <IconButton
                                icon=IconName::Close
                                small=true
                                label=Signal::derive(move || i.t("关闭", "Dismiss"))
                                on:click=move |_| error.set(None)
                            />
                        </div>
                    </Show>

                    <Show when=move || connected.get() && show_terminal.get()>
                        {move || peer_store.get_value().map(|peer| view! { <crate::terminal::Terminal peer=peer on_close=resume_video/> })}
                    </Show>

                    <Show when=move || !connected.get()>
                        <div class="gate">
                            {move || {
                                if checking.get() {
                                    view! { <span class="spinner" style="color:var(--text-tertiary)"></span> }
                                        .into_any()
                                } else if !is_setup.get() {
                                    view! {
                                        <div class="card">
                                            <h1 class="card-title">{move || i.t("设置设备", "Device setup")}</h1>
                                            <p class="card-sub">
                                                {move || i.t("选择登录方式，之后可以在设置里修改。", "Choose how to sign in. You can change it later in Settings.")}
                                            </p>
                                            <Field label=Signal::derive(move || i.t("登录方式", "Sign-in"))>
                                                <select
                                                    on:change=move |ev| setup_mode.set(event_target_value(&ev))
                                                >
                                                    <option value="noPassword" prop:selected=move || setup_mode.get() == "noPassword">
                                                        {move || i.t("不设密码（同一网络中任何人都能连接）", "No password (anyone on this network can connect)")}
                                                    </option>
                                                    <option value="password" prop:selected=move || setup_mode.get() == "password">{move || i.t("需要密码", "Require a password")}</option>
                                                </select>
                                            </Field>
                                            <Show when=move || setup_mode.get() == "password">
                                                <Field label=Signal::derive(move || i.t("密码", "Password"))>
                                                    <input
                                                        type="password"
                                                        autocomplete="new-password"
                                                        prop:value=move || setup_pw.get()
                                                        on:input=move |ev| setup_pw.set(event_target_value(&ev))
                                                    />
                                                </Field>
                                            </Show>
                                            <Button block=true on:click=do_setup>
                                                {move || i.t("完成设置", "Complete setup")}
                                            </Button>
                                            <div class="err">{move || error.get().unwrap_or_default()}</div>
                                        </div>
                                    }
                                        .into_any()
                                } else if needs_login.get() {
                                    view! {
                                        <div class="card">
                                            <h1 class="card-title">{move || i.t("登录", "Sign in")}</h1>
                                            <p class="card-sub">{move || i.t("输入设备密码。", "Enter the device password.")}</p>
                                            <Field label=Signal::derive(move || i.t("密码", "Password"))>
                                                <input
                                                    type="password"
                                                    autocomplete="current-password"
                                                    prop:value=move || password.get()
                                                    on:input=move |ev| password.set(event_target_value(&ev))
                                                    on:keydown=move |ev: web_sys::KeyboardEvent| {
                                                        if ev.key() == "Enter" {
                                                            do_login(());
                                                        }
                                                    }
                                                />
                                            </Field>
                                            <Button block=true on:click=move |_| do_login(())>
                                                {move || i.t("登录", "Log in")}
                                            </Button>
                                            <div class="err">{move || error.get().unwrap_or_default()}</div>
                                        </div>
                                    }
                                        .into_any()
                                } else {
                                    view! {
                                        <div class="card">
                                            <h1 class="card-title">"rkbmc"</h1>
                                            <p class="card-sub mono">{host.get_value()}</p>
                                            <Show when=move || no_password.get()>
                                                <Callout>
                                                    {move || i.t(
                                                        "未设置密码。同一网络中的任何人都能连接、控制这台电脑，并打开设备的 root 终端。连接后可在 设置 → 访问与安全 中设置密码。",
                                                        "No password is set. Anyone on this network can connect, control this machine and open a root shell on the device. After connecting, set one in Settings → Access & security.",
                                                    )}
                                                </Callout>
                                            </Show>
                                            <Button
                                                block=true
                                                disabled=Signal::derive(move || conn_state.get() == "connecting")
                                                on:click=do_connect
                                            >
                                                <Show when=move || conn_state.get() == "connecting" || reconnecting.get() != 0>
                                                    <span class="spinner"></span>
                                                </Show>
                                                {move || match conn_state.get().as_str() {
                                                    _ if reconnecting.get() > 0 => i.t("正在重新连接…", "Reconnecting…"),
                                                    "connecting" => i.t("连接中…", "Connecting…"),
                                                    "lost" if taken_over.get() => i.t("在这里继续使用", "Use it here instead"),
                                                    "lost" | "error" => i.t("重新连接", "Reconnect"),
                                                    _ => i.t("连接", "Connect"),
                                                }}
                                            </Button>
                                            <div class="err">{move || error.get().unwrap_or_default()}</div>
                                        </div>
                                    }
                                        .into_any()
                                }
                            }}
                        </div>
                    </Show>
                </div>
            </main>

            <Show when=move || connected.get()>
                <crate::settings::Settings
                    control_mode=control_mode
                    shell=show_terminal
                    switching=switching
                    switch_error=switch_error
                    on_target_change=set_target
                    on_shell=open_shell
                    mouse_relative=mouse_relative
                    on_relative_mouse_change=set_relative_mouse
                    open=show_settings
                    rpc=rpc_store
                    peer=peer_store
                    no_password=no_password
                    theme=theme
                    nav=settings_nav
                />
            </Show>

            <Show when=move || ocr_view.get().is_some()>
                <div class="scrim"></div>
                <div
                    class="dialog"
                    role="dialog"
                    aria-modal="true"
                    aria-labelledby="ocr-title"
                    data-modal="1"
                    tabindex="-1"
                    node_ref=ocr_ref
                    on:keydown=move |ev: web_sys::KeyboardEvent| {
                        if ev.key() == "Escape" {
                            ocr_copy_msg.set(String::new());
                            ocr_view.set(None);
                        }
                    }
                >
                    <div class="card">
                        <h1 class="card-title" id="ocr-title">
                            {move || {
                                if ocr_view.get().is_some_and(|v| v.is_busy()) {
                                    i.t("正在识别屏幕文字", "Reading the screen")
                                } else {
                                    i.t("识别到的文字", "Recognized text")
                                }
                            }}
                        </h1>
                        <p class="card-sub ocr-status" aria-live="polite">
                            <Show when=move || ocr_view.get().is_some_and(|v| v.is_busy())>
                                <span class="spinner"></span>
                            </Show>
                            {move || {
                                let copied = ocr_copy_msg.get();
                                let status = ocr_view.get().map(|v| v.status(i)).unwrap_or_default();
                                if copied.is_empty() { status } else { format!("{status} · {copied}") }
                            }}
                        </p>
                        <Show when=move || ocr_view.get().is_some_and(|v| v.text().is_some())>
                            <textarea rows="10" readonly=true aria-labelledby="ocr-title" prop:value=move || {
                                ocr_view
                                    .get()
                                    .and_then(|v| v.text().map(str::to_string))
                                    .unwrap_or_default()
                            }></textarea>
                        </Show>
                        <div class="actions">
                            <Button
                                variant=Variant::Secondary
                                on:click=move |_| {
                                    ocr_copy_msg.set(String::new());
                                    ocr_view.set(None);
                                }
                            >
                                {move || i.t("关闭", "Close")}
                            </Button>
                            <Button
                                variant=Variant::Secondary
                                disabled=Signal::derive(move || {
                                    ocr_view.get().is_none_or(|v| v.is_busy())
                                })
                                on:click=do_ocr
                            >
                                {move || i.t("重新识别", "Read again")}
                            </Button>
                            <Button
                                disabled=Signal::derive(move || {
                                    ocr_view.get().is_none_or(|v| v.text().is_none())
                                })
                                on:click=copy_ocr
                            >
                                {move || i.t("复制", "Copy")}
                            </Button>
                        </div>
                    </div>
                </div>
            </Show>
        </div>
    }
}

/// Automatic reconnect attempts before the gate waits for a click.
const RECONNECT_TRIES: u32 = 30;
/// A session lost sooner than this after it came up counts as a quick drop.
const SHORT_SESSION_MS: f64 = 30_000.0;
/// Quick drops in a row after which the page stops reconnecting on its own.
const MAX_QUICK_DROPS: u32 = 3;

fn parse_video(p: &Value) -> VideoInfo {
    VideoInfo {
        ready: p.get("ready").and_then(Value::as_bool).unwrap_or(false),
        no_signal: p.get("error").and_then(Value::as_str) == Some(VIDEO_ERROR_NO_SIGNAL),
        width: p.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
        height: p.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
    }
}

fn parse_leds(p: &Value) -> Leds {
    Leds {
        num: p.get("num_lock").and_then(Value::as_bool).unwrap_or(false),
        caps: p.get("caps_lock").and_then(Value::as_bool).unwrap_or(false),
    }
}
