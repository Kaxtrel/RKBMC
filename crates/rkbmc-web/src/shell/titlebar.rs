use leptos::prelude::*;
use rkbmc_proto::remote::ControlMode;

use crate::i18n::use_i18n;
use crate::ui::{IconButton, IconName};

/// Top bar of the content column: page title and a status chip on the left,
/// page actions (the children) on the right. In focus mode CSS turns it into
/// an overlay that only shows while `peek` is set.
#[component]
pub fn Titlebar(
    #[prop(into)] connected: Signal<bool>,
    #[prop(into)] status: Signal<(&'static str, &'static str)>,
    show_settings: RwSignal<bool>,
    mode: RwSignal<Option<ControlMode>>,
    shell: RwSignal<bool>,
    switching: RwSignal<bool>,
    on_target_change: Callback<ControlMode>,
    on_shell: Callback<()>,
    #[prop(into)] chip: Signal<Option<String>>,
    #[prop(into)] peek: Signal<bool>,
    children: Children,
) -> impl IntoView {
    let i = use_i18n();
    let host = StoredValue::new(
        web_sys::window().and_then(|w| w.location().host().ok()).unwrap_or_default(),
    );
    view! {
        <header class="titlebar" class:peek=move || peek.get() data-chrome="1">
            <div class="tb-left">
                <span
                    class="tb-status"
                    role="status"
                    title=move || format!("{} · {}", status.get().0, host.get_value())
                    aria-label=move || status.get().0
                >
                    <span class=move || format!("dot {}", status.get().1) aria-hidden="true"></span>
                    <Show when=move || !connected.get()>
                        <span class="tb-status-label">{move || status.get().0}</span>
                    </Show>
                </span>
                <Show when=move || connected.get()>
                    <ControlTargetSelect mode=mode shell=shell switching=switching on_change=on_target_change on_shell=on_shell/>
                </Show>
                {move || chip.get().map(|c| view! { <span class="chip">{c}</span> })}
            </div>
            <div class="tb-right">
                {children()}
                <IconButton
                    icon=IconName::Sliders
                    label=Signal::derive(move || i.t("设置", "Settings"))
                    active=Signal::derive(move || show_settings.get())
                    disabled=Signal::derive(move || !connected.get())
                    on:click=move |_| show_settings.set(true)
                />
            </div>
        </header>
    }
}

#[component]
pub(crate) fn ControlTargetSelect(
    mode: RwSignal<Option<ControlMode>>,
    shell: RwSignal<bool>,
    switching: RwSignal<bool>,
    on_change: Callback<ControlMode>,
    on_shell: Callback<()>,
) -> impl IntoView {
    let i = use_i18n();
    let change = move |event| {
        let select = event_target::<web_sys::HtmlSelectElement>(&event);
        if select.value() == "shell" {
            on_shell.run(());
            return;
        }
        let requested = match select.value().as_str() {
            "hdmi" => ControlMode::Hdmi,
            "desktop" => ControlMode::Desktop,
            _ => return,
        };
        let Some(current) = mode.get_untracked() else { return };
        select.set_value(if shell.get_untracked() {
            "shell"
        } else {
            match current {
                ControlMode::Hdmi => "hdmi",
                ControlMode::Desktop => "desktop",
            }
        });
        on_change.run(requested);
    };

    view! {
        <select
            aria-label=move || i.t("控制目标", "Control target")
            on:change=change
            disabled=move || switching.get() || mode.get().is_none()
        >
            <option value="" disabled prop:selected=move || mode.get().is_none()>
                {move || i.t("远程控制", "Remote control")}
            </option>
            <option value="desktop" prop:selected=move || !shell.get() && mode.get() == Some(ControlMode::Desktop)>
                "Linux"
            </option>
            <option value="shell" prop:selected=move || shell.get()>
                "Shell"
            </option>
            <option value="hdmi" prop:selected=move || !shell.get() && mode.get() == Some(ControlMode::Hdmi)>
                "Windows"
            </option>
        </select>
    }
}
