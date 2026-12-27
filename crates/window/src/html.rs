//! Shows the HTML of mail in WebKit, which draws it in a process of its own without rights. Nothing
//! in the mail can run, load anything or lead anywhere (ADR-0017).
use gtk4::{gdk, glib, prelude::*};
use std::fs;
use webkit6::{self as webkit, prelude::*};

/// Blocks every address that is not part of the mail. The language of these rules knows no "or".
const RULES: &str = r#"[
    {"trigger":{"url-filter":".*"},"action":{"type":"block"}},
    {"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}},
    {"trigger":{"url-filter":"^about:"},"action":{"type":"ignore-previous-rules"}}
]"#;
/// Allows the mail its own styles and embedded pictures, and no fonts, frames, media or forms.
const POLICY: &str = "default-src 'none'; img-src data:; style-src 'unsafe-inline'; \
    form-action 'none'; base-uri 'none'";
/// How much memory a mail may use, in MiB, and how often WebKit looks, in seconds. A small picture
/// can unpack to gigabytes.
const MEMORY: u32 = 1024;
const LOOK: f64 = 0.25;

/// Starts WebKit. `clicked` gets the address of a link, which is not followed. An error means that
/// the rules are not in force, and then there is nothing to show mail in.
pub async fn view(clicked: impl Fn(&str) + 'static) -> Result<webkit::WebView, glib::Error> {
    // WebKit wants the rules as a file. They hold nothing from the mail.
    let name = format!("aether-rules-{}", std::process::id());
    let dir = glib::user_runtime_dir().join(name);
    let store = webkit::UserContentFilterStore::new(&dir.to_string_lossy());
    let rules = glib::Bytes::from_static(RULES.as_bytes());
    let filter = store.save_future("offline", &rules).await;
    let _ = fs::remove_dir_all(dir);
    let content = webkit::UserContentManager::new();
    content.add_filter(&filter?);
    let theme = webkit::UserStyleSheet::new(
        ":root { color-scheme: dark; }",
        webkit::UserContentInjectedFrames::TopFrame,
        webkit::UserStyleLevel::User,
        &[],
        &[],
    );
    content.add_style_sheet(&theme);

    let settings = webkit::Settings::new();
    settings.set_enable_javascript(false);
    settings.set_enable_javascript_markup(false);
    settings.set_enable_media(false);
    settings.set_enable_page_cache(false);
    // Otherwise it forgets commands while it is still scrolling.
    settings.set_enable_smooth_scrolling(false);
    let mut memory = webkit::MemoryPressureSettings::new();
    memory.set_memory_limit(MEMORY);
    // Its process ends at the limit, and `web-process-terminated` tells.
    memory.set_kill_threshold(1.0);
    memory.set_poll_interval(LOOK);
    let context = webkit::WebContext::builder()
        .memory_pressure_settings(&memory)
        .build();
    let view = webkit::WebView::builder()
        .web_context(&context)
        .network_session(&webkit::NetworkSession::new_ephemeral())
        .settings(&settings)
        .user_content_manager(&content)
        .default_content_security_policy(POLICY)
        .vexpand(true)
        .visible(false)
        .build();
    view.set_background_color(&gdk::RGBA::TRANSPARENT);
    view.connect_decide_policy(move |_, decision, _| {
        let action = decision.downcast_ref::<webkit::NavigationPolicyDecision>();
        let Some(action) = action.and_then(|decision| decision.navigation_action()) else {
            return false;
        };
        let address = action.request().and_then(|request| request.uri());
        // The mail itself, or a place in it.
        let page = address
            .as_deref()
            .and_then(|address| address.split('#').next());
        if page == Some("about:blank") {
            return false;
        }
        decision.ignore();
        if let (webkit::NavigationType::LinkClicked, Some(address)) =
            (action.navigation_type(), address)
        {
            clicked(&address);
        }
        true
    });
    // It offers to open and save things.
    view.connect_context_menu(|_, _, _| true);
    Ok(view)
}

/// Scrolls by a part of the page.
pub fn scroll(view: &webkit::WebView, part: f64) {
    let height = f64::from(view.height());
    // As everywhere in GTK, one line is the height to the power of 2/3.
    let lines = (part * height / height.powf(2.0 / 3.0)).round() as i32;
    let command = if part < 0.0 {
        "ScrollLineUp"
    } else {
        "ScrollLineDown"
    };
    for _ in 0..lines.abs().max(1) {
        view.execute_editing_command(command);
    }
}
