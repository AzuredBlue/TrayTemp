//! The pixel sizes Plasma draws the tray icons at. Every size sent costs CPU on each change of
//! the number, as Plasma fetches them all again, so only the needed ones are.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::font::{config_files, modified};

/// Plasma's tray icon size, before the screen's scale.
const TRAY_ICON: f32 = 22.0;

/// Sent when the drawn size isn't known: 22 px is the panel's size, 32 px that of the popup with
/// the hidden icons, and 44 px the panel's at 2x scale.
const ANY: [u32; 3] = [22, 32, 44];

/// The icon sizes for the screens and tray settings, reread when those change.
pub struct IconSizes {
    /// KWin's screens and Plasma's panels, with the modification time when last read.
    files: [(PathBuf, Option<SystemTime>); 2],
    pub px: Vec<u32>,
}

impl IconSizes {
    /// None of the files are looked at outside Wayland, where KWin's may be a leftover.
    pub fn load() -> IconSizes {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let file = |name| {
            let path = config_files(name).into_iter().next().filter(|_| wayland);
            (path.unwrap_or_default(), None)
        };
        let mut s = IconSizes {
            files: [
                file("kwinoutputconfig.json"),
                file("plasma-org.kde.plasma.desktop-appletsrc"),
            ],
            px: ANY.into(),
        };
        s.refresh();
        s
    }

    /// Rereads the files if either changed; true if the sizes did too. Costs one `stat` per file
    /// and no allocation when nothing changed.
    pub fn refresh(&mut self) -> bool {
        let mut changed = false;
        for (path, stamp) in &mut self.files {
            let now = modified(path);
            changed |= now != *stamp;
            *stamp = now;
        }
        if !changed {
            return false;
        }
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        let px = match (read(&self.files[0].0), read(&self.files[1].0)) {
            (Some(outputs), Some(panels)) => icon_sizes(&outputs, &panels),
            _ => ANY.into(),
        };
        let differ = px != self.px;
        self.px = px;
        differ
    }
}

/// The panel's icon size on every screen KWin remembers, unplugged ones included, or `ANY` if
/// Plasma draws the icons at another size: scaled with the panel, or in the hidden icons' popup.
fn icon_sizes(outputs: &str, panels: &str) -> Vec<u32> {
    let other_size = panels.lines().any(|l| {
        l == "scaleIconsToFit=true" || l.starts_with("hiddenItems=") && l.contains("traytemp-")
    });
    let mut px: Vec<u32> = scales(outputs).map(|s| (TRAY_ICON * s).round() as u32).collect();
    if other_size || px.is_empty() {
        return ANY.into();
    }
    px.sort_unstable();
    px.dedup();
    px
}

/// Every plausible `"scale": number` in KWin's JSON.
fn scales(outputs: &str) -> impl Iterator<Item = f32> + '_ {
    outputs.split("\"scale\"").skip(1).filter_map(|rest| {
        let rest = rest.trim_start().strip_prefix(':')?;
        let number = rest.split([',', '}', '\n']).next()?;
        number.trim().parse().ok().filter(|s| (0.5..=4.0).contains(s))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUTS: &str = r#"[{"data": [
        {"connectorName": "eDP-1", "scale": 1, "scaleSource": 3},
        {"scale": 1.3
        }, {"scale":1}], "name": "outputs"}]"#;

    #[test]
    fn one_size_per_screen_scale() {
        assert_eq!(icon_sizes(OUTPUTS, "[General]\nhiddenItems=discord\n"), [22, 29]);
        assert_eq!(icon_sizes(r#"{"scale": 2}"#, ""), [44]);
    }

    #[test]
    fn every_size_when_drawn_size_is_unknown() {
        assert_eq!(icon_sizes("[]", ""), ANY);
        assert_eq!(icon_sizes(r#"{"scale": 0}"#, ""), ANY);
        assert_eq!(icon_sizes(OUTPUTS, "scaleIconsToFit=true"), ANY);
        assert_eq!(icon_sizes(OUTPUTS, "hiddenItems=a,traytemp-cpu"), ANY);
    }
}
