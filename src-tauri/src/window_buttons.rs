//! Linux AppImage only: show the same window buttons (minimize, maximize, close) as the rest of the desktop.
//!
//! An AppImage carries its own copy of GTK and its settings schemas. The titlebar layout default in that
//! copy is `appmenu:close`, while many desktops (Ubuntu's, for one) change the default through an
//! override file the bundle cannot see, so the window showed a Close button only. The layout the desktop
//! really uses is read with the host's own `gsettings` and handed to GTK. Nothing else is touched, and
//! nothing happens outside an AppImage (the system GTK already reads the right setting there).

use std::process::{Command, Stdio};

/// What GTK accepts in a decoration layout, as `left-items:right-items`, items separated by commas.
const ITEMS: [&str; 7] = ["icon", "menu", "appmenu", "minimize", "maximize", "close", "spacer"];

/// Turns `gsettings get` output (`':minimize,maximize,close'`) into a layout GTK accepts, or `None` when it
/// is empty or holds anything other than the known button names (a surprising value is ignored, not applied).
pub(crate) fn parse_layout(raw: &str) -> Option<String> {
    let layout = raw.trim().trim_matches('\'').trim_matches('"').trim();
    if layout.is_empty() || layout.len() > 80 || layout.matches(':').count() > 1 {
        return None;
    }
    let known = layout.split([':', ',']).filter(|t| !t.is_empty()).all(|t| ITEMS.contains(&t));
    let any = layout.split([':', ',']).any(|t| !t.is_empty());
    (known && any).then(|| layout.to_string())
}

/// The layout the desktop uses, read with the host's `gsettings` and without the bundle's libraries.
fn host_layout() -> Option<String> {
    let out = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.wm.preferences", "button-layout"])
        // The AppImage points the loader and GSettings at its own copies; the host tool needs its own.
        .env_remove("LD_LIBRARY_PATH")
        .env_remove("GSETTINGS_SCHEMA_DIR")
        .env_remove("LD_PRELOAD")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_layout(&String::from_utf8_lossy(&out.stdout))
}

/// Applies the desktop's layout when running from an AppImage. Call on the main thread after GTK starts.
/// Returns what was applied, for the debug log.
pub(crate) fn apply_if_appimage() -> Option<String> {
    use gtk::prelude::GtkSettingsExt;
    std::env::var_os("APPIMAGE")?;
    let layout = host_layout()?;
    gtk::Settings::default()?.set_gtk_decoration_layout(Some(&layout));
    Some(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_usual_gsettings_output() {
        assert_eq!(parse_layout("':minimize,maximize,close'\n").as_deref(), Some(":minimize,maximize,close"));
        assert_eq!(parse_layout("'close,minimize,maximize:'").as_deref(), Some("close,minimize,maximize:"));
        assert_eq!(parse_layout("'appmenu:close'").as_deref(), Some("appmenu:close"));
        assert_eq!(parse_layout("\"icon:minimize,close\"").as_deref(), Some("icon:minimize,close"));
    }

    #[test]
    fn ignores_empty_or_surprising_values() {
        for bad in ["", "''", "'  '", "':'", "'a:b:c'", "'minimize;rm -rf'", "'minimize,evil:close'", "@s ''", "'close:close:close'"] {
            assert_eq!(parse_layout(bad), None, "{bad}");
        }
        assert_eq!(parse_layout(&format!("'{}'", "close,".repeat(30))), None, "overlong");
    }
}
