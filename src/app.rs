use crate::sensor::{valid_temp, Kind, Reading, Sensor};
use crate::settings::Settings;
use crate::stats::{Stats, Summary, Temp};
use crate::tooltip::tooltip;

const KINDS: [Kind; 2] = [Kind::Cpu, Kind::Gpu];

/// What changed during a tick, indexed by `Kind::index()`.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Changes {
    pub value: [bool; 2],
    pub tooltip: [bool; 2],
}

impl Changes {
    pub fn any(&self) -> bool {
        self.value.iter().chain(self.tooltip.iter()).any(|&b| b)
    }
}

pub struct App {
    pub settings: Settings,
    sensors: [Option<Box<dyn Sensor>>; 2],
    stats: [Stats; 2],
    /// Last value of each sensor, in °C.
    last: [Option<f32>; 2],
    summaries: [Option<Summary>; 2],
    tips: [String; 2],
}

impl App {
    pub fn new(
        settings: Settings,
        cpu: Option<Box<dyn Sensor>>,
        gpu: Option<Box<dyn Sensor>>,
    ) -> App {
        App {
            settings,
            sensors: [cpu, gpu],
            stats: [Stats::default(), Stats::default()],
            last: [None, None],
            summaries: [None, None],
            tips: [tooltip(Kind::Cpu, None), tooltip(Kind::Gpu, None)],
        }
    }

    /// Reads each enabled sensor once and reports what changed.
    pub fn tick(&mut self) -> Changes {
        let mut changes = Changes::default();
        for k in KINDS {
            let i = k.index();
            if !self.enabled(k) {
                continue;
            }
            let before = self.shown(k);
            let Some(sensor) = self.sensors[i].as_mut() else {
                continue;
            };
            let last = match sensor.read() {
                Reading::Temp(t) if valid_temp(t) => {
                    self.stats[i].push(t);
                    Some(t)
                }
                Reading::Temp(_) | Reading::Unavailable => None,
                Reading::Asleep => self.last[i],
            };
            self.last[i] = last;
            changes.value[i] = self.shown(k) != before;
            changes.tooltip[i] = self.update_tip(k);
        }
        changes
    }

    /// Makes the tooltip anew if a value in it changed; true if so.
    fn update_tip(&mut self, k: Kind) -> bool {
        let i = k.index();
        let summary = self.stats[i].summary(self.settings.decimals);
        let changed = summary != self.summaries[i];
        if changed {
            self.summaries[i] = summary;
            self.tips[i] = tooltip(k, summary);
        }
        changed
    }

    /// Shows the values with one decimal, or without; no sensor is read.
    pub fn toggle_decimals(&mut self) -> Changes {
        self.settings.decimals = !self.settings.decimals;
        for k in KINDS {
            self.update_tip(k);
        }
        Changes { value: [true; 2], tooltip: [true; 2] }
    }

    /// Value to draw; `None` means "--".
    pub fn shown(&self, k: Kind) -> Option<Temp> {
        self.last[k.index()].map(|t| Temp::new(t.into(), self.settings.decimals))
    }

    pub fn tooltip(&self, k: Kind) -> &str {
        &self.tips[k.index()]
    }

    pub fn enabled(&self, k: Kind) -> bool {
        match k {
            Kind::Cpu => self.settings.cpu_enabled,
            Kind::Gpu => self.settings.gpu_enabled,
        }
    }

    /// Replaces the sensor, e.g. after the CPU driver is installed. Stats are kept; the shown
    /// value is cleared until the new sensor reads one.
    pub fn set_sensor(&mut self, k: Kind, s: Option<Box<dyn Sensor>>) {
        self.sensors[k.index()] = s;
        self.last[k.index()] = None;
    }

    /// Starts the statistics over, for a sensor of other hardware.
    #[cfg(target_os = "linux")]
    pub fn reset_stats(&mut self, k: Kind) {
        let i = k.index();
        self.stats[i] = Stats::default();
        self.summaries[i] = None;
        self.tips[i] = tooltip(k, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    struct Fake(Arc<Mutex<VecDeque<Reading>>>);

    impl Sensor for Fake {
        fn read(&mut self) -> Reading {
            self.0.lock().unwrap().pop_front().unwrap_or(Reading::Unavailable)
        }
    }

    fn fake(r: Vec<Reading>) -> (Box<dyn Sensor>, Arc<Mutex<VecDeque<Reading>>>) {
        let q = Arc::new(Mutex::new(VecDeque::from(r)));
        (Box::new(Fake(q.clone())), q)
    }

    fn app(cpu: Vec<Reading>, gpu: Vec<Reading>) -> App {
        App::new(Settings::default(), Some(fake(cpu).0), Some(fake(gpu).0))
    }

    #[test]
    fn same_value_no_redraw() {
        let mut a = app(vec![Reading::Temp(50.2), Reading::Temp(49.9)], vec![]);
        a.tick();
        let c = a.tick();
        assert!(!c.value[0]);
        assert!(!c.tooltip[0]);
    }

    #[test]
    fn invalid_and_unavailable_show_none_keep_stats() {
        let mut a = app(
            vec![
                Reading::Temp(60.0),
                Reading::Temp(0.0),
                Reading::Unavailable,
                Reading::Temp(40.0),
            ],
            vec![],
        );
        a.tick();
        a.tick();
        assert_eq!(a.shown(Kind::Cpu), None);
        a.tick();
        assert_eq!(a.shown(Kind::Cpu), None);
        a.tick();
        assert_eq!(a.tooltip(Kind::Cpu), "CPU: 40°C\nMin: 40°C\nMax: 60°C\nAvg: 50°C");
    }

    #[test]
    fn decimals_apply_without_a_new_reading() {
        let mut a = app(vec![Reading::Temp(38.125), Reading::Temp(38.25)], vec![]);
        a.tick();
        a.toggle_decimals();
        assert_eq!(a.shown(Kind::Cpu), Some(Temp::Tenths(381)));
        assert_eq!(a.tooltip(Kind::Cpu), "CPU: 38.1°C\nMin: 38.1°C\nMax: 38.1°C\nAvg: 38.1°C");
        assert!(a.tick().value[0]);
        a.toggle_decimals();
        assert_eq!(a.shown(Kind::Cpu), Some(Temp::Whole(38)));
    }

    #[test]
    fn asleep_keeps_last() {
        let mut a = app(vec![], vec![Reading::Temp(45.0), Reading::Asleep]);
        a.tick();
        let c = a.tick();
        assert_eq!(a.shown(Kind::Gpu), Some(Temp::Whole(45)));
        assert!(!c.value[1]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn another_card_starts_the_statistics_over() {
        let mut a = app(vec![], vec![Reading::Temp(80.0)]);
        a.tick();
        a.set_sensor(Kind::Gpu, Some(fake(vec![Reading::Temp(40.0)]).0));
        a.reset_stats(Kind::Gpu);
        a.tick();
        assert_eq!(a.tooltip(Kind::Gpu), "GPU: 40°C\nMin: 40°C\nMax: 40°C\nAvg: 40°C");
    }

    #[test]
    fn disabled_not_read() {
        let (g, q) = fake(vec![Reading::Temp(45.0)]);
        let s = Settings {
            gpu_enabled: false,
            ..Settings::default()
        };
        let mut a = App::new(s, None, Some(g));
        a.tick();
        assert_eq!(q.lock().unwrap().len(), 1);
    }
}
