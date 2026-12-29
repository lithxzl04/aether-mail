//! Shows the HTML of mail in WebKit, which draws it in a process of its own without rights. Nothing
//! in the mail can run, load anything or lead anywhere (ADR-0017).
use gtk4::{gdk, glib, prelude::*};
use std::{fs, sync::OnceLock, time::Duration};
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
/// WebKit's name for the filter that Apple's mail program uses. It is not documented, so it can be
/// missing after an update.
const FILTER: &str = "ColorFilter";
/// How long the picture of a mail may take that tells how bright it is.
const DRAWING: Duration = Duration::from_secs(1);

/// Whose colours a mail has (ADR-0032).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Colours {
    /// Those of the sender, turned from light to dark. Pictures stay as they are.
    Darkened,
    /// Those of the sender, and light text on the dark page where there are none.
    Dark,
    /// Those of the sender on white, as they are usually meant.
    Original,
}

impl Colours {
    fn style(self) -> &'static str {
        match self {
            // The filter leaves out what has no colour in any style sheet, so there is one here.
            // The usual blue of links would be too dark after it.
            Self::Darkened => {
                ":root { color-scheme: light; color: #000; \
                    -apple-color-filter: apple-invert-lightness(); } \
                :link { color: #003a9e; }"
            }
            Self::Dark => ":root { color-scheme: dark; }",
            Self::Original => ":root { color-scheme: light; }",
        }
    }
}

fn has(html: &str, words: &[&str]) -> bool {
    let has = |word: &str| {
        let mut parts = html.as_bytes().windows(word.len());
        parts.any(|part| part.eq_ignore_ascii_case(word.as_bytes()))
    };
    words.iter().any(|word| has(word))
}

/// The colours that a mail gets at first, and whether others may fit better once it is drawn.
pub fn colours(html: &str, filter: bool) -> (Colours, bool) {
    match filter {
        // The sender has something for dark windows, but maybe only another picture.
        true if has(html, &["prefers-color-scheme"]) => (Colours::Dark, true),
        // It may be dark already.
        true => (Colours::Darkened, has(html, &["background", "bgcolor"])),
        // Dark text would be invisible on the dark page, and light text on a light one.
        false if has(html, &["color", "background", "text="]) => (Colours::Original, false),
        false => (Colours::Dark, false),
    }
}

fn filter() -> Option<webkit::Feature> {
    let all = webkit::Settings::all_features()?;
    let mut all = (0..all.length()).filter_map(|at| all.get(at));
    all.find(|one| one.identifier().is_some_and(|name| name == FILTER))
}

/// Whether this WebKit can darken mail.
pub fn darkens() -> bool {
    static THERE: OnceLock<bool> = OnceLock::new();
    *THERE.get_or_init(|| filter().is_some())
}

/// Gives the mail other colours, also while it is shown. `before` is what this returned last.
pub fn paint(
    view: &webkit::WebView,
    before: Option<&webkit::UserStyleSheet>,
    colours: Colours,
) -> webkit::UserStyleSheet {
    let style = webkit::UserStyleSheet::new(
        colours.style(),
        webkit::UserContentInjectedFrames::TopFrame,
        webkit::UserStyleLevel::User,
        &[],
        &[],
    );
    if let Some(content) = view.user_content_manager() {
        if let Some(before) = before {
            content.remove_style_sheet(before);
        }
        content.add_style_sheet(&style);
    }
    view.set_background_color(match colours {
        Colours::Original => &gdk::RGBA::WHITE,
        _ => &gdk::RGBA::TRANSPARENT,
    });
    style
}

/// What a mail looks like. Both numbers go from 0 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    /// How much of the page it covers with a background, text or pictures.
    covered: f64,
    /// How light that part is.
    light: f64,
}

impl Seen {
    /// `points` have blue, green, red and how much they cover, in this order. The colours are
    /// multiplied with the last one already.
    fn new(points: &[u8]) -> Self {
        let (mut light, mut covered, mut all) = (0.0, 0.0, 0.0);
        // Every fourth one is enough.
        for point in points.as_chunks::<4>().0.iter().step_by(4) {
            let [blue, green, red, cover] = point.map(|part| f64::from(part) / 255.0);
            light += 0.0722 * blue + 0.7152 * green + 0.2126 * red;
            covered += cover;
            all += 1.0;
        }
        Self {
            covered: covered / f64::max(all, 1.0),
            light: light / f64::max(covered, 1.0),
        }
    }
}

impl Colours {
    /// The colours that fit better to the dark window, if these do not.
    pub fn better(self, seen: Seen) -> Option<Self> {
        let (page, light) = (seen.covered > 0.5, seen.light > 0.5);
        match self {
            // It was dark, and the filter made it light.
            Self::Darkened if page && light => Some(Self::Dark),
            // A light page, or dark text on the window's own.
            Self::Dark if page == light => Some(Self::Darkened),
            _ => None,
        }
    }
}

/// Lets WebKit draw the mail for us. It does that only for what is shown, but that can be almost
/// transparent. `None` if it takes too long.
pub async fn look(view: &webkit::WebView) -> Option<Seen> {
    let picture = view.snapshot_future(
        webkit::SnapshotRegion::Visible,
        webkit::SnapshotOptions::TRANSPARENT_BACKGROUND,
    );
    let picture = glib::future_with_timeout(DRAWING, picture).await;
    let picture = picture.ok()?.ok()?;
    let line = picture.width() as usize * 4;
    let mut points = vec![0; line * picture.height() as usize];
    picture.download(&mut points, line);
    Some(Seen::new(&points))
}

/// Starts WebKit. `clicked` gets the address of a link, which is not followed. An error means that
/// the rules are not in force, and then there is nothing to show mail in.
pub async fn view(clicked: impl Fn(&str) + 'static) -> Result<webkit::WebView, glib::Error> {
    // WebKit wants the rules as a file. They hold nothing from the mail.
    let name = format!("aether-rules-{}", std::process::id());
    let dir = glib::user_runtime_dir().join(name);
    let store = webkit::UserContentFilterStore::new(&dir.to_string_lossy());
    let rules = glib::Bytes::from_static(RULES.as_bytes());
    let rules = store.save_future("offline", &rules).await;
    let _ = fs::remove_dir_all(dir);
    let content = webkit::UserContentManager::new();
    content.add_filter(&rules?);

    let settings = webkit::Settings::new();
    if let Some(filter) = filter() {
        settings.set_feature_enabled(&filter, true);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mail_is_darkened_and_measured_if_it_can_be_dark_already() {
        let simple = "<p>Hello</p>";
        let text = "<p style='COLOR:#000'>Hello</p>";
        let card = "<table BGCOLOR=white><tr><td>Hello</table>";
        let first = |html, filter| colours(html, filter);
        assert_eq!(first(simple, true), (Colours::Darkened, false));
        assert_eq!(first(text, true), (Colours::Darkened, false));
        assert_eq!(first(card, true), (Colours::Darkened, true));
        let own = "<style>@media (Prefers-color-scheme: dark) { p { color: #fff } }</style>";
        assert_eq!(first(own, true), (Colours::Dark, true));
        // Without the filter nothing may be dark on dark, or light on light.
        assert_eq!(first(simple, false), (Colours::Dark, false));
        for html in [text, card, "<body Text=black>Hello"] {
            assert_eq!(first(html, false), (Colours::Original, false));
        }
    }

    #[test]
    fn what_does_not_fit_to_the_dark_window_is_changed() {
        let better = |colours: Colours, parts: &[(usize, [u8; 4])]| {
            let parts = parts.iter().flat_map(|(n, point)| [*point].repeat(*n * 4));
            colours.better(Seen::new(&parts.flatten().collect::<Vec<_>>()))
        };
        let (white, dark) = ([255, 255, 255, 255], [51, 51, 51, 255]);
        let nothing = [0; 4];
        // The usual one, and one that was dark already.
        assert_eq!(better(Colours::Darkened, &[(1, white), (9, dark)]), None);
        assert_eq!(
            better(Colours::Darkened, &[(9, white), (1, dark)]),
            Some(Colours::Dark)
        );
        // Only text, or a small card, on the window's own page.
        assert_eq!(better(Colours::Darkened, &[(1, white), (9, nothing)]), None);
        assert_eq!(
            better(Colours::Darkened, &[(1, white), (3, dark), (6, nothing)]),
            None
        );
        // A dark version by the sender, and some that do not deserve the name.
        assert_eq!(better(Colours::Dark, &[(1, white), (9, dark)]), None);
        assert_eq!(better(Colours::Dark, &[(1, white), (9, nothing)]), None);
        assert_eq!(
            better(Colours::Dark, &[(9, white), (1, dark)]),
            Some(Colours::Darkened)
        );
        assert_eq!(
            better(Colours::Dark, &[(1, dark), (9, nothing)]),
            Some(Colours::Darkened)
        );
        // What the user wants stays.
        assert_eq!(better(Colours::Original, &[(9, white), (1, dark)]), None);
    }
}
