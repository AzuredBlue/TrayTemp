use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The path is escaped twice, as the Desktop Entry Specification asks: for the quoted argument,
/// then its backslashes again as those of any value. A `%` starts a field code.
pub fn desktop_entry(exe: &Path) -> String {
    let exe = exe.display().to_string();
    // Linux adds this to the path of a running exe that was replaced, as by an update.
    let exe = exe.strip_suffix(" (deleted)").unwrap_or(&exe);
    let mut exec = String::new();
    for c in exe.chars() {
        match c {
            '"' | '`' | '$' => exec.extend(["\\\\", c.encode_utf8(&mut [0; 4])]),
            '\\' => exec.push_str("\\\\\\\\"),
            '%' => exec.push_str("%%"),
            _ => exec.push(c),
        }
    }
    format!(
        "[Desktop Entry]\nType=Application\nName=TrayTemp\nExec=\"{exec}\"\nX-GNOME-Autostart-enabled=true\n"
    )
}

fn entry_path() -> std::io::Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => {
            let home = std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .ok_or_else(|| std::io::Error::new(ErrorKind::NotFound, "HOME is not set"))?;
            PathBuf::from(home).join(".config")
        }
    };
    Ok(base.join("autostart").join("traytemp.desktop"))
}

/// Whether TrayTemp starts on login. Plasma's settings can change it too: they delete the file,
/// or switch it off with `Hidden`.
pub fn autostart() -> bool {
    entry_path().and_then(std::fs::read_to_string).is_ok_and(|entry| starts(&entry))
}

fn starts(entry: &str) -> bool {
    let hidden = entry.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == "Hidden");
    !hidden.is_some_and(|(_, v)| v.trim() == "true")
}

/// Writes or removes `<config dir>/autostart/traytemp.desktop`.
pub fn set_autostart(enabled: bool) -> std::io::Result<()> {
    let path = entry_path()?;
    if enabled {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, desktop_entry(&std::env::current_exe()?))
    } else {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_escapes_the_path() {
        let entry = desktop_entry(Path::new(r#"/a b/50%/$x`"\t"#));
        assert!(entry.contains("\nExec=\"/a b/50%%/\\\\$x\\\\`\\\\\"\\\\\\\\t\"\n"), "{entry}");
        assert!(desktop_entry(Path::new("/opt/traytemp")).contains("\nExec=\"/opt/traytemp\"\n"));
    }

    #[test]
    fn exec_of_a_replaced_exe() {
        let entry = desktop_entry(Path::new("/opt/traytemp (deleted)"));
        assert!(entry.contains("\nExec=\"/opt/traytemp\"\n"), "{entry}");
    }

    #[test]
    fn plasma_switches_an_entry_off() {
        let entry = desktop_entry(Path::new("/opt/traytemp"));
        assert!(starts(&entry));
        assert!(!starts(&format!("{entry}Hidden=true\n")));
        assert!(starts(&format!("{entry}Hidden=false\n")));
    }
}
