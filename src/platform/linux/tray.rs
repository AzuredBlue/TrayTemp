use std::path::Path;
use std::sync::mpsc::Sender;

use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use ksni::{Category, Icon, MenuItem, ToolTip, Tray};

use super::autostart::autostart;
use crate::render::{render_value, Canvas, OsFont, TextStyle};
use crate::sensor::{hwmon, Kind};
use crate::settings::Settings;
use crate::stats::Temp;

pub const INTERVALS: [u32; 4] = [1, 2, 5, 10];

/// What a menu click asks the main loop to do.
pub enum Action {
    ToggleCpu,
    ToggleGpu,
    /// Whether to read the NVIDIA card rather than the other one.
    SetGpu(bool),
    ToggleDecimals,
    SetInterval(u32),
    ToggleAutostart,
    Exit,
}

/// The settings the menu needs to draw its checkmarks.
#[derive(Clone, Copy)]
pub struct Prefs {
    pub cpu: bool,
    pub gpu: bool,
    /// Whether this computer has a GPU sensor.
    pub gpu_found: bool,
    /// The maker of the card that is not NVIDIA's, when there is a choice between the two.
    pub other_gpu: Option<&'static str>,
    pub gpu_nvidia: bool,
    pub decimals: bool,
    pub interval_s: u32,
    pub autostart: bool,
}

impl Prefs {
    pub fn new(s: &Settings, gpu_found: bool) -> Prefs {
        Prefs {
            cpu: s.cpu_enabled,
            gpu: s.gpu_enabled,
            gpu_found,
            other_gpu: hwmon::gpu_beside_nvidia(Path::new("/sys")),
            gpu_nvidia: s.gpu_nvidia,
            decimals: s.decimals,
            interval_s: s.interval_s,
            autostart: autostart(),
        }
    }
}

pub struct SensorTray {
    pub kind: Kind,
    /// The number at every size, drawn by the main loop: callbacks run on the tray's thread.
    pub icons: Vec<Icon>,
    pub tip_title: String,
    pub tip_desc: String,
    pub prefs: Prefs,
    pub tx: Sender<Action>,
}

impl SensorTray {
    pub fn set_tip(&mut self, tip: &str) {
        let (title, desc) = tip.split_once('\n').unwrap_or((tip, ""));
        self.tip_title.clear();
        self.tip_title.push_str(title);
        self.tip_desc.clear();
        self.tip_desc.push_str(desc);
    }
}

/// The number as one pixmap per size in `sizes`.
pub fn icons(
    value: Option<Temp>,
    sizes: &[u32],
    mut font: Option<&mut OsFont>,
    style: TextStyle,
) -> Vec<Icon> {
    sizes
        .iter()
        .map(|&size| icon(render_value(value, size, font.as_deref_mut(), style)))
        .collect()
}

fn icon(canvas: Canvas) -> Icon {
    let mut data = Vec::with_capacity(canvas.px.len() * 4);
    for p in &canvas.px {
        data.extend_from_slice(&p.to_be_bytes());
    }
    Icon {
        width: canvas.w as i32,
        height: canvas.h as i32,
        data,
    }
}

fn send(tx: &Sender<Action>, action: Action) {
    // The receiver only disappears while the app is exiting.
    let _ = tx.send(action);
}

impl Tray for SensorTray {
    fn id(&self) -> String {
        match self.kind {
            Kind::Cpu => "traytemp-cpu",
            Kind::Gpu => "traytemp-gpu",
        }
        .into()
    }

    fn title(&self) -> String {
        format!("TrayTemp {}", self.kind.label())
    }

    /// Plasma orders its tray by category and lets nobody move an icon: `Hardware` is the far
    /// right, past the network and volume, and `ApplicationStatus` the left, with other apps.
    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.tip_title.clone(),
            description: self.tip_desc.clone(),
            ..Default::default()
        }
    }

    /// Plasma's settings may have changed it since the menu was last open.
    fn menu_about_to_show(&mut self) {
        self.prefs.autostart = autostart();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let p = self.prefs;
        let only_one = p.cpu != p.gpu;
        let cpu_tx = self.tx.clone();
        let gpu_tx = self.tx.clone();
        let decimals_tx = self.tx.clone();
        let radio_tx = self.tx.clone();
        let autostart_tx = self.tx.clone();
        let exit_tx = self.tx.clone();
        let mut items = vec![
            CheckmarkItem {
                label: "Show CPU temperature".into(),
                enabled: !(only_one && p.cpu),
                checked: p.cpu,
                activate: Box::new(move |_| send(&cpu_tx, Action::ToggleCpu)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: if p.gpu_found {
                    "Show GPU temperature"
                } else {
                    "Show GPU temperature (no sensor found)"
                }
                .into(),
                enabled: p.gpu_found && !(only_one && p.gpu),
                checked: p.gpu,
                activate: Box::new(move |_| send(&gpu_tx, Action::ToggleGpu)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Show decimals".into(),
                checked: p.decimals,
                activate: Box::new(move |_| send(&decimals_tx, Action::ToggleDecimals)),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "Refresh".into(),
                submenu: vec![RadioGroup {
                    selected: INTERVALS
                        .iter()
                        .position(|&i| i == p.interval_s)
                        .unwrap_or(1),
                    select: Box::new(move |_, i| {
                        if let Some(&s) = INTERVALS.get(i) {
                            send(&radio_tx, Action::SetInterval(s));
                        }
                    }),
                    options: INTERVALS
                        .iter()
                        .map(|s| RadioItem {
                            label: format!("{s} s"),
                            ..Default::default()
                        })
                        .collect(),
                }
                .into()],
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Start on login".into(),
                checked: p.autostart,
                activate: Box::new(move |_| send(&autostart_tx, Action::ToggleAutostart)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Exit".into(),
                activate: Box::new(move |_| send(&exit_tx, Action::Exit)),
                ..Default::default()
            }
            .into(),
        ];
        if let Some(other) = p.other_gpu {
            let tx = self.tx.clone();
            let choice = SubMenu {
                label: "Graphics card".into(),
                submenu: vec![RadioGroup {
                    selected: usize::from(p.gpu_nvidia),
                    select: Box::new(move |_, i| send(&tx, Action::SetGpu(i == 1))),
                    options: [other, "NVIDIA (may keep it from sleeping)"]
                        .map(|label| RadioItem { label: label.into(), ..Default::default() })
                        .into(),
                }
                .into()],
                ..Default::default()
            };
            // Under "Show GPU temperature".
            items.insert(2, choice.into());
        }
        items
    }
}
