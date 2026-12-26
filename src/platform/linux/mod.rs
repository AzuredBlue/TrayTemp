mod autostart;
mod font;
mod sizes;
mod tray;

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use ksni::blocking::{Handle, TrayMethods};

use crate::app::{App, Changes};
use crate::sensor::{hwmon, nvml::NvmlSensor, Kind, Sensor};
use crate::settings::Settings;
use crate::stats::Temp;
use font::DesktopText;
use sizes::IconSizes;
use tray::{Action, Prefs, SensorTray};

/// What the numbers are drawn with.
struct Look {
    text: DesktopText,
    sizes: IconSizes,
}

impl Look {
    fn icons(&mut self, value: Option<Temp>) -> Vec<ksni::Icon> {
        tray::icons(value, &self.sizes.px, self.text.font.as_mut(), self.text.style)
    }

    /// Rereads the desktop's settings; true if the numbers need redrawing.
    fn refresh(&mut self) -> bool {
        let text = self.text.refresh();
        self.sizes.refresh() || text
    }
}

type Trays = [Option<Handle<SensorTray>>; 2];

/// Set when this computer has no GPU sensor: the GPU icon is then off and can't be turned on.
/// Holds the user's own `gpu_enabled`, which is what gets saved, so the icon is back once there
/// is a sensor.
type NoGpu = Option<bool>;

const KINDS: [Kind; 2] = [Kind::Cpu, Kind::Gpu];

fn spawn_tray(
    app: &App,
    look: &mut Look,
    k: Kind,
    tx: &Sender<Action>,
    no_gpu: NoGpu,
) -> Result<Handle<SensorTray>, ksni::Error> {
    let mut tray = SensorTray {
        kind: k,
        icons: look.icons(app.shown(k)),
        tip_title: String::new(),
        tip_desc: String::new(),
        prefs: Prefs::new(&app.settings, no_gpu.is_none()),
        tx: tx.clone(),
    };
    tray.set_tip(app.tooltip(k));
    // At login the desktop's tray may start after TrayTemp; the icon then appears with it.
    tray.assume_sni_available(true).spawn()
}

fn apply_changes(app: &App, trays: &Trays, look: &mut Look, changes: Changes) {
    for k in KINDS {
        let i = k.index();
        if !(changes.value[i] || changes.tooltip[i]) {
            continue;
        }
        if let Some(h) = &trays[i] {
            let icons = changes.value[i].then(|| look.icons(app.shown(k)));
            h.update(|t| {
                if let Some(icons) = icons {
                    t.icons = icons;
                }
                t.set_tip(app.tooltip(k));
            });
        }
    }
}

fn sync_prefs(app: &App, trays: &Trays, no_gpu: NoGpu) {
    let prefs = Prefs::new(&app.settings, no_gpu.is_none());
    for h in trays.iter().flatten() {
        h.update(|t| t.prefs = prefs);
    }
}

/// Starts or stops the tray of `k` to match its enabled setting.
fn sync_tray(
    app: &mut App,
    trays: &mut Trays,
    look: &mut Look,
    k: Kind,
    tx: &Sender<Action>,
    no_gpu: NoGpu,
) {
    let i = k.index();
    if app.enabled(k) && trays[i].is_none() {
        app.set_sensor(k, open_sensor(k, app.settings.gpu_nvidia));
        let changes = app.tick();
        match spawn_tray(app, look, k, tx, no_gpu) {
            Ok(h) => trays[i] = Some(h),
            Err(e) => {
                eprintln!("traytemp: cannot show the {} tray icon: {e}", k.label());
                match k {
                    Kind::Cpu => app.settings.cpu_enabled = false,
                    Kind::Gpu => app.settings.gpu_enabled = false,
                }
                app.set_sensor(k, None);
            }
        }
        apply_changes(app, trays, look, changes);
    } else if !app.enabled(k) {
        if let Some(h) = trays[i].take() {
            h.shutdown().wait();
        }
        app.set_sensor(k, None);
    }
}

fn save(settings: &Settings, no_gpu: NoGpu) {
    let settings = Settings {
        gpu_enabled: no_gpu.unwrap_or(settings.gpu_enabled),
        ..settings.clone()
    };
    if let Err(e) = settings.save() {
        eprintln!("traytemp: cannot save settings: {e}");
    }
}

/// Applies a menu action. Returns false when the app should exit.
fn handle_action(
    app: &mut App,
    trays: &mut Trays,
    look: &mut Look,
    tx: &Sender<Action>,
    action: Action,
    no_gpu: NoGpu,
) -> bool {
    match action {
        Action::Exit => return false,
        Action::ToggleCpu => {
            if !app.settings.cpu_enabled || app.settings.gpu_enabled {
                app.settings.cpu_enabled = !app.settings.cpu_enabled;
                sync_tray(app, trays, look, Kind::Cpu, tx, no_gpu);
            }
        }
        Action::ToggleGpu => {
            if no_gpu.is_none() && (!app.settings.gpu_enabled || app.settings.cpu_enabled) {
                app.settings.gpu_enabled = !app.settings.gpu_enabled;
                sync_tray(app, trays, look, Kind::Gpu, tx, no_gpu);
            }
        }
        Action::SetGpu(nvidia) => {
            if nvidia != app.settings.gpu_nvidia {
                app.settings.gpu_nvidia = nvidia;
                app.reset_stats(Kind::Gpu);
                if app.settings.gpu_enabled {
                    app.set_sensor(Kind::Gpu, open_sensor(Kind::Gpu, nvidia));
                    app.tick();
                    apply_changes(app, trays, look, Changes { value: [true; 2], tooltip: [true; 2] });
                }
            }
        }
        Action::ToggleDecimals => {
            let changes = app.toggle_decimals();
            apply_changes(app, trays, look, changes);
        }
        Action::SetInterval(s) => app.settings.interval_s = s,
        Action::ToggleAutostart => {
            let want = !autostart::autostart();
            match autostart::set_autostart(want) {
                Ok(()) => app.settings.autostart = want,
                Err(e) => eprintln!("traytemp: cannot change autostart: {e}"),
            }
        }
    }
    save(&app.settings, no_gpu);
    sync_prefs(app, trays, no_gpu);
    true
}

/// Opens the sensor of `k`; it is dropped again when the kind is disabled. `nvidia` is which card
/// to try first. NVML is not opened when the other one is there, as it can wake the NVIDIA card.
fn open_sensor(k: Kind, nvidia: bool) -> Option<Box<dyn Sensor>> {
    let sys = Path::new("/sys");
    let nvml = || NvmlSensor::open().map(|s| Box::new(s) as Box<dyn Sensor>);
    let other = || hwmon::find_gpu(sys).map(|s| Box::new(s) as Box<dyn Sensor>);
    match k {
        Kind::Cpu => hwmon::find_cpu(sys).map(|s| Box::new(s) as Box<dyn Sensor>),
        Kind::Gpu => {
            if nvidia {
                nvml().or_else(other)
            } else {
                other().or_else(nvml)
            }
        }
    }
}

/// Claims this user's single TrayTemp instance, so autostart plus a manual start can't show the
/// icons twice: a lock on a file in the runtime folder (else the settings folder), released when
/// the process exits. `Err` when another instance holds it; `Ok(None)` when no lock file can be
/// made, and TrayTemp runs without the guard.
fn claim_single_instance() -> Result<Option<File>, ()> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or_else(|| Settings::path()?.parent().map(Path::to_path_buf));
    let Some(dir) = dir else {
        return Ok(None);
    };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(file) = File::create(dir.join("traytemp.lock")) else {
        return Ok(None);
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Err(()),
        Err(TryLockError::Error(_)) => Ok(None),
    }
}

/// Has every thread allocate from one heap: with so little to allocate, a heap per thread only
/// wastes memory.
fn use_one_heap() {
    #[cfg(target_env = "gnu")]
    {
        extern "C" {
            fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        const M_ARENA_MAX: std::ffi::c_int = -8;
        // SAFETY: matches malloc.h; called before any other thread starts.
        unsafe { mallopt(M_ARENA_MAX, 1) };
    }
}

/// Gives freed heap memory back to the system, which glibc otherwise keeps. Looking up the font
/// and fitting the numbers to a new size free over 1 MB.
fn release_free_memory() {
    #[cfg(target_env = "gnu")]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // SAFETY: matches malloc.h, and it may be called at any time from any thread.
        unsafe { malloc_trim(0) };
    }
}

pub fn run() {
    use_one_heap();
    // Held until `run` returns, which is when the process ends.
    let Ok(_instance) = claim_single_instance() else {
        return;
    };
    let mut settings = Settings::load();
    // Opened even when the GPU is off, to learn whether it can be turned on.
    let gpu = open_sensor(Kind::Gpu, settings.gpu_nvidia);
    let no_gpu = gpu.is_none().then_some(settings.gpu_enabled);
    if no_gpu.is_some() {
        settings.gpu_enabled = false;
        // One icon must stay, as it holds the menu.
        settings.cpu_enabled = true;
    }
    let gpu = gpu.filter(|_| settings.gpu_enabled);
    let cpu = settings.cpu_enabled.then(|| open_sensor(Kind::Cpu, false)).flatten();
    let mut app = App::new(settings, cpu, gpu);
    let mut look = Look { text: DesktopText::load(), sizes: IconSizes::load() };
    let (tx, rx) = channel();
    let mut trays: Trays = [None, None];

    app.tick();
    for k in KINDS {
        if app.enabled(k) {
            match spawn_tray(&app, &mut look, k, &tx, no_gpu) {
                Ok(h) => trays[k.index()] = Some(h),
                Err(e) => {
                    eprintln!("traytemp: cannot create the {} tray icon: {e}", k.label());
                    eprintln!(
                        "traytemp: a StatusNotifierWatcher (e.g. KDE Plasma) on the session bus is required"
                    );
                    std::process::exit(1);
                }
            }
        }
    }

    release_free_memory();
    let mut last_tick = Instant::now();
    loop {
        let interval = Duration::from_secs(u64::from(app.settings.interval_s));
        let wait = (last_tick + interval).saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(action) => {
                if !handle_action(&mut app, &mut trays, &mut look, &tx, action, no_gpu) {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                last_tick = Instant::now();
                let mut changes = app.tick();
                // A new desktop font, text colour or icon size redraws both numbers.
                let redraw = look.refresh();
                if redraw {
                    changes.value = [true, true];
                }
                if changes.any() {
                    apply_changes(&app, &trays, &mut look, changes);
                }
                if redraw {
                    release_free_memory();
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    for h in trays.iter().flatten() {
        h.shutdown().wait();
    }
}
