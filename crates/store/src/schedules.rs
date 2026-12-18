//! Scheduled tasks: agents Capitaine starts on its own, on the days and at the time chosen
//! (`schedules.json`). Times are the machine's local time.
//!
//! A task runs once a day at most. When the app isn't open at its time, it runs when the app
//! opens later that day; a day the app never opens is skipped. Saving a task never starts it at
//! once, even when its time today has passed.

use jiff::Span;
use jiff::civil::{Date, DateTime, Time};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::paths;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTask {
    pub id: String,
    pub name: String,
    pub project_id: String,
    /// What the agent is told: its first message in a chat, its prompt in a terminal.
    pub prompt: String,
    /// The time of day it starts, local time.
    pub time: Time,
    /// The days it starts, Monday first.
    pub days: [bool; 7],
    /// The agent it starts: Claude, Gemini or Codex.
    #[serde(default, skip_serializing_if = "crate::session::AgentKind::is_claude")]
    pub agent: crate::session::AgentKind,
    /// In a chat (true) or in a terminal.
    #[serde(default = "yes")]
    pub chat: bool,
    /// In an isolated copy of the repository (a git worktree on a branch of its own).
    #[serde(default)]
    pub isolated: bool,
    /// The permission mode the agent starts in (`settings::PERMISSION_MODES`).
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The runs up to this moment are done (or skipped): moved on when it runs, and when it's saved,
    /// so that a time already past today doesn't start it at once.
    #[serde(default)]
    pub settled_until: Option<DateTime>,
    /// When it last started an agent.
    #[serde(default)]
    pub last_run: Option<DateTime>,
}

fn yes() -> bool {
    true
}

fn default_mode() -> String {
    "default".into()
}

/// Monday to Friday.
pub const WEEKDAYS: [bool; 7] = [true, true, true, true, true, false, false];
pub const EVERY_DAY: [bool; 7] = [true; 7];
const WEEKEND: [bool; 7] = [false, false, false, false, false, true, true];

/// The days' initials, Monday first, as the day picker shows them.
pub const DAY_LETTERS: [&str; 7] = ["L", "M", "M", "J", "V", "S", "D"];
const DAY_NAMES: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const DAY_SHORT: [&str; 7] = ["lun", "mar", "mer", "jeu", "ven", "sam", "dim"];

impl ScheduledTask {
    /// When it starts on `date`, if it starts that day.
    pub fn run_on(&self, date: Date) -> Option<DateTime> {
        self.days[date.weekday().to_monday_zero_offset() as usize].then(|| date.to_datetime(self.time))
    }

    /// Whether it should start now: its time today has come and that run isn't done yet.
    pub fn due(&self, now: DateTime) -> bool {
        self.enabled
            && self
                .run_on(now.date())
                .is_some_and(|at| at <= now && self.settled_until.is_none_or(|settled| at > settled))
    }

    /// When it starts next: now when it's due, else its next time to come. None when it's off or
    /// has no day.
    pub fn next_run(&self, now: DateTime) -> Option<DateTime> {
        if !self.enabled {
            return None;
        }
        if self.due(now) {
            return Some(now);
        }
        (0..=7)
            .filter_map(|d| now.date().checked_add(Span::new().days(d)).ok())
            .filter_map(|date| self.run_on(date))
            .find(|at| *at > now)
    }

    /// Its days and time: "En semaine à 08:30", "Lun, mer, ven à 18:00".
    pub fn schedule_label(&self) -> String {
        let days = match self.days {
            EVERY_DAY => "Tous les jours".to_string(),
            WEEKDAYS => "En semaine".to_string(),
            WEEKEND => "Le week-end".to_string(),
            [false, false, false, false, false, false, false] => return "Aucun jour choisi".into(),
            days => {
                let picked: Vec<usize> = (0..7).filter(|&i| days[i]).collect();
                if let [one] = picked[..] {
                    format!("Le {}", DAY_NAMES[one])
                } else {
                    let list = picked.iter().map(|&i| DAY_SHORT[i]).collect::<Vec<_>>().join(", ");
                    capitalize(&list)
                }
            }
        };
        format!("{days} à {}", format_time(self.time))
    }
}

/// `08:30`.
pub fn format_time(time: Time) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// A time as typed: `8:30`, `08:30`, `8h30`, `8 h 30`, `8h`, `8`.
pub fn parse_time(text: &str) -> Option<Time> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    let (hours, minutes) = match text.split_once([':', 'h']) {
        Some((h, m)) => (h, if m.is_empty() { "0" } else { m }),
        None => (text.as_str(), "0"),
    };
    if hours.is_empty() || hours.len() > 2 || minutes.len() > 2 {
        return None;
    }
    Time::new(hours.parse().ok()?, minutes.parse().ok()?, 0, 0).ok()
}

/// A moment, said from `now`: "aujourd'hui à 08:30", "demain à 08:30", "lundi à 08:30",
/// "hier à 08:30", "le 12/12 à 08:30".
pub fn when_label(at: DateTime, now: DateTime) -> String {
    let days = at.date().since(now.date()).map(|span| span.get_days()).unwrap_or(i32::MAX);
    let day = match days {
        0 => "aujourd'hui".to_string(),
        1 => "demain".to_string(),
        -1 => "hier".to_string(),
        2..=6 => DAY_NAMES[at.weekday().to_monday_zero_offset() as usize].to_string(),
        _ => format!("le {:02}/{:02}", at.day(), at.month()),
    };
    format!("{day} à {}", format_time(at.time()))
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[derive(Default, Serialize, Deserialize)]
struct StoreFile {
    tasks: Vec<ScheduledTask>,
}

/// The scheduled tasks, in the order they were made.
pub struct Schedules {
    file: PathBuf,
    tasks: Vec<ScheduledTask>,
}

impl Schedules {
    pub fn load() -> Self {
        Self::load_from(paths::data_dir().join("schedules.json"))
    }

    pub fn load_from(file: PathBuf) -> Self {
        let tasks = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<StoreFile>(&text).ok())
            .map(|data| data.tasks)
            .unwrap_or_default();
        Self { file, tasks }
    }

    pub fn list(&self) -> &[ScheduledTask] {
        &self.tasks
    }

    pub fn get(&self, id: &str) -> Option<&ScheduledTask> {
        self.tasks.iter().find(|t| t.id == id)
    }

    /// Adds the task, or replaces the one with its id. Its runs up to `now` are settled: saving
    /// never starts it.
    pub fn put(&mut self, mut task: ScheduledTask, now: DateTime) {
        task.settled_until = Some(now);
        match self.tasks.iter_mut().find(|t| t.id == task.id) {
            Some(existing) => *existing = task,
            None => self.tasks.push(task),
        }
        self.save();
    }

    pub fn remove(&mut self, id: &str) {
        self.tasks.retain(|t| t.id != id);
        self.save();
    }

    /// Turns a task on or off. Turned back on, the runs it missed while off are skipped.
    pub fn set_enabled(&mut self, id: &str, enabled: bool, now: DateTime) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) {
            task.enabled = enabled;
            task.settled_until = Some(now);
            self.save();
        }
    }

    /// The tasks due at `now`, marked as run: each starts once.
    pub fn take_due(&mut self, now: DateTime) -> Vec<ScheduledTask> {
        let mut due = Vec::new();
        for task in self.tasks.iter_mut().filter(|t| t.due(now)) {
            task.settled_until = Some(now);
            task.last_run = Some(now);
            due.push(task.clone());
        }
        if !due.is_empty() {
            self.save();
        }
        due
    }

    /// A task started by hand ("Lancer maintenant"): its last run. Its schedule doesn't change.
    pub fn mark_run(&mut self, id: &str, now: DateTime) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) {
            task.last_run = Some(now);
            self.save();
        }
    }

    /// The task that starts next, and when.
    pub fn next(&self, now: DateTime) -> Option<(&ScheduledTask, DateTime)> {
        self.tasks.iter().filter_map(|t| Some((t, t.next_run(now)?))).min_by_key(|(_, at)| *at)
    }

    fn save(&self) {
        let data = StoreFile { tasks: self.tasks.clone() };
        if let Ok(bytes) = serde_json::to_vec_pretty(&data) {
            let _ = paths::write_atomic(&self.file, &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(date: &str, time: &str) -> DateTime {
        format!("{date}T{time}").parse().unwrap()
    }

    // 2026-12-14 is a Monday.
    fn task(days: [bool; 7], time: &str, settled: Option<DateTime>) -> ScheduledTask {
        ScheduledTask {
            agent: Default::default(),
            id: "t".into(),
            name: "Revue du matin".into(),
            project_id: "p".into(),
            prompt: "Fais le point".into(),
            time: parse_time(time).unwrap(),
            days,
            chat: true,
            isolated: false,
            mode: "default".into(),
            enabled: true,
            settled_until: settled,
            last_run: None,
        }
    }

    #[test]
    fn due_once_its_time_has_come_that_day() {
        let t = task(WEEKDAYS, "08:30", Some(at("2026-12-13", "20:00")));
        assert!(!t.due(at("2026-12-14", "08:29")));
        assert!(t.due(at("2026-12-14", "08:30")));
        // The app opened later that day: it still runs.
        assert!(t.due(at("2026-12-14", "17:00")));
        // Not on a Saturday.
        assert!(!t.due(at("2026-12-19", "09:00")));
    }

    #[test]
    fn a_run_done_or_saved_after_its_time_is_not_due() {
        // Run at 08:30: not again that day.
        let t = task(WEEKDAYS, "08:30", Some(at("2026-12-14", "08:30")));
        assert!(!t.due(at("2026-12-14", "12:00")));
        assert!(t.due(at("2026-12-15", "08:30")));
        // Saved at 10:00, for 08:30: tomorrow, not now.
        let t = task(WEEKDAYS, "08:30", Some(at("2026-12-14", "10:00")));
        assert!(!t.due(at("2026-12-14", "10:01")));
    }

    #[test]
    fn a_missed_day_is_skipped() {
        // Settled Friday; the app opens Monday at 07:00, before Monday's time.
        let t = task(EVERY_DAY, "08:30", Some(at("2026-12-11", "08:30")));
        assert!(!t.due(at("2026-12-14", "07:00")));
    }

    #[test]
    fn off_tasks_never_run() {
        let mut t = task(EVERY_DAY, "08:30", None);
        t.enabled = false;
        assert!(!t.due(at("2026-12-14", "09:00")));
        assert_eq!(t.next_run(at("2026-12-14", "09:00")), None);
    }

    #[test]
    fn next_run_skips_days_off() {
        let now = at("2026-12-18", "09:00"); // a Friday, after the time
        let t = task(WEEKDAYS, "08:30", Some(at("2026-12-18", "08:30")));
        assert_eq!(t.next_run(now), Some(at("2026-12-21", "08:30")));
        let t = task([false; 7], "08:30", None);
        assert_eq!(t.next_run(now), None);
    }

    #[test]
    fn take_due_runs_each_task_once() {
        let dir = std::env::temp_dir().join(format!("capitaine-schedules-{}", uuid::Uuid::new_v4()));
        let mut schedules = Schedules::load_from(dir.join("schedules.json"));
        schedules.put(task(EVERY_DAY, "08:30", None), at("2026-12-13", "20:00"));
        assert_eq!(schedules.take_due(at("2026-12-14", "08:30")).len(), 1);
        assert!(schedules.take_due(at("2026-12-14", "08:31")).is_empty());
        // Saved, then read back.
        let again = Schedules::load_from(dir.join("schedules.json"));
        assert_eq!(again.list()[0].last_run, Some(at("2026-12-14", "08:30")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn times_as_typed() {
        let t = |h, m| Time::new(h, m, 0, 0).ok();
        assert_eq!(parse_time("8:30"), t(8, 30));
        assert_eq!(parse_time("08:05"), t(8, 5));
        assert_eq!(parse_time("8h30"), t(8, 30));
        assert_eq!(parse_time("8 h 30"), t(8, 30));
        assert_eq!(parse_time("8h"), t(8, 0));
        assert_eq!(parse_time("18"), t(18, 0));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("8:61"), None);
        assert_eq!(parse_time("demain"), None);
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn labels() {
        assert_eq!(task(WEEKDAYS, "08:30", None).schedule_label(), "En semaine à 08:30");
        assert_eq!(task(EVERY_DAY, "07:00", None).schedule_label(), "Tous les jours à 07:00");
        let mwf = [true, false, true, false, true, false, false];
        assert_eq!(task(mwf, "18:00", None).schedule_label(), "Lun, mer, ven à 18:00");
        let monday = [true, false, false, false, false, false, false];
        assert_eq!(task(monday, "09:00", None).schedule_label(), "Le lundi à 09:00");
        let now = at("2026-12-18", "09:00");
        assert_eq!(when_label(at("2026-12-18", "08:30"), now), "aujourd'hui à 08:30");
        assert_eq!(when_label(at("2026-12-19", "08:30"), now), "demain à 08:30");
        assert_eq!(when_label(at("2026-12-21", "08:30"), now), "lundi à 08:30");
        assert_eq!(when_label(at("2026-12-17", "08:30"), now), "hier à 08:30");
        assert_eq!(when_label(at("2026-12-01", "08:30"), now), "le 01/12 à 08:30");
    }
}
