//! Settings > Dock > "A button for every window" in the Always one bar style: the windows of one app are not gathered under one
//! icon, each stands in the middle island as an item of its own, as on a taskbar that never combines its buttons.
//!
//! HOW. The island is built from groups of windows, one group per app (`rf_win::dock::identity::running_groups`). With the switch on
//! a group of several windows is handed on as several groups of one window each, under the same key ([`split`]): pins, names, icons
//! and launches are then worked out by the rules every app goes by (`model::merge`), a pin takes the window that was seen first and
//! the others stand among the running apps. The items made that way share their app's key, and the island tells its items apart by
//! the key (icon cache, hover preview, animations), so every item after the first of a key is given a key of its own
//! ([`distinct_keys`]).
//!
//! WHAT IT COSTS. With the switch off, one atomic read per refresh of an island.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use rf_win::dock::DockItem;
use rf_win::tasklist::Task;

use crate::settings::Settings;

/// The switch is on and the style is Always one bar (read where the island has no `App`).
static ON: AtomicBool = AtomicBool::new(false);

/// The windows in the order they were first seen. A group's tasks come with the window used last first: by that order the buttons
/// of one app would change places at every click.
static SEEN: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// More windows than this are not remembered: the oldest that are no longer listed are forgotten first.
const REMEMBERED: usize = 1024;

/// What sets a window's own key apart from its app's. With a slash in it the key is neither a package id nor an AppUserModelID
/// (`model::looks_packaged`, `ownpins::app_id_of`), so a pin made from such an item is found by its program, as it should be.
const MARK: &str = "/window:";

/// What [`ON`] is for these settings: the switch, with the Dock on and in the Always one bar style.
pub fn wanted(s: &Settings) -> bool {
    s.dock_separate_windows && s.dock_enabled && !s.dock_unified && s.dock_backdrop_always
}

/// Called with the settings before the islands list their windows (the dock's start and each reading of the file).
pub fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// The groups as the island takes them: as they are with the switch off, a group per window with it on. Splitting what is split
/// already changes nothing (the island applies the groups it kept again after a drop).
pub fn split(groups: Vec<(String, Vec<Task>)>) -> Vec<(String, Vec<Task>)> {
    if !ON.load(Ordering::Relaxed) || groups.iter().all(|(_, tasks)| tasks.len() < 2) {
        return groups;
    }
    let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    split_with(&mut seen, groups)
}

fn split_with(seen: &mut Vec<isize>, groups: Vec<(String, Vec<Task>)>) -> Vec<(String, Vec<Task>)> {
    for task in groups.iter().flat_map(|(_, tasks)| tasks) {
        if !seen.contains(&task.hwnd) {
            seen.push(task.hwnd);
        }
    }
    if seen.len() > REMEMBERED {
        // (another monitor's island lists other windows: only what is long gone is dropped, not what this island does not show)
        let old = seen.len() - REMEMBERED;
        let listed = |h: &isize| groups.iter().any(|(_, tasks)| tasks.iter().any(|t| t.hwnd == *h));
        let mut ix = 0;
        seen.retain(|h| {
            ix += 1;
            ix > old || listed(h)
        });
    }
    let place = |h: isize| seen.iter().position(|s| *s == h).unwrap_or(usize::MAX);
    let mut out = Vec::with_capacity(groups.len());
    for (key, mut tasks) in groups {
        if tasks.len() < 2 {
            out.push((key, tasks));
            continue;
        }
        tasks.sort_by_key(|t| place(t.hwnd));
        out.extend(tasks.into_iter().map(|t| (key.clone(), vec![t])));
    }
    out
}

/// Gives every running item after the first of a key a key of its own, made of the app's key and the item's window. Does nothing
/// with the switch off: no two items share a key then.
pub fn distinct_keys(items: &mut [DockItem]) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let mut taken: Vec<String> = Vec::new();
    for item in items {
        let DockItem::App(app) = item else { continue };
        if !taken.contains(&app.key) {
            taken.push(app.key.clone());
        } else if let Some(hwnd) = app.windows.first() {
            app.key = format!("{}{MARK}{hwnd}", app.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_win::dock::model::{self, DockApp, IconSource};

    fn task(hwnd: isize) -> Task {
        Task { hwnd, title: format!("w{hwnd}"), pid: 1, exe: Some(std::path::PathBuf::from(r"C:\a\app.exe")), app_id: None, relaunch: None, minimized: false }
    }

    fn keys(groups: &[(String, Vec<Task>)]) -> Vec<(&str, Vec<isize>)> {
        groups.iter().map(|(k, t)| (k.as_str(), t.iter().map(|t| t.hwnd).collect())).collect()
    }

    #[test]
    fn a_group_of_several_windows_becomes_a_group_per_window_in_the_order_first_seen() {
        let mut seen = Vec::new();
        let first = split_with(&mut seen, vec![("a".into(), vec![task(1), task(2)]), ("b".into(), vec![task(3)])]);
        assert_eq!(keys(&first), [("a", vec![1]), ("a", vec![2]), ("b", vec![3])]);
        // the window used last comes first in the listing: the buttons keep their places, a new window takes the end of its app's
        let later = split_with(&mut seen, vec![("a".into(), vec![task(4), task(2), task(1)]), ("b".into(), vec![task(3)])]);
        assert_eq!(keys(&later), [("a", vec![1]), ("a", vec![2]), ("a", vec![4]), ("b", vec![3])]);
        // what is split already stays as it is
        let again = split_with(&mut seen, later.clone());
        assert_eq!(keys(&again), keys(&later));
    }

    #[test]
    fn windows_long_gone_are_forgotten_and_listed_ones_are_not() {
        let mut seen: Vec<isize> = (1..=REMEMBERED as isize + 10).collect();
        split_with(&mut seen, vec![("a".into(), vec![task(2), task(5000)])]);
        assert!(seen.len() <= REMEMBERED + 1);
        assert!(seen.contains(&2), "a listed window keeps its place however old it is");
        assert!(!seen.contains(&1));
        assert_eq!(seen.last(), Some(&5000));
    }

    #[test]
    fn items_of_one_app_get_keys_of_their_own() {
        let app = |key: &str, hwnd: isize| {
            DockItem::App(DockApp { key: key.into(), name: "A".into(), pinned: false, launch: None, icon: IconSource::Window(hwnd), active: false, windows: vec![hwnd] })
        };
        let mut items = vec![app("pkg_1abc!app", 1), app("pkg_1abc!app", 2), DockItem::Separator, app("b", 3)];
        ON.store(true, Ordering::Relaxed);
        distinct_keys(&mut items);
        ON.store(false, Ordering::Relaxed);
        let got: Vec<&str> = items.iter().filter_map(|i| if let DockItem::App(a) = i { Some(a.key.as_str()) } else { None }).collect();
        assert_eq!(got, ["pkg_1abc!app", "pkg_1abc!app/window:2", "b"]);
        // a window's own key is no package id: nothing is looked up by it
        assert!(model::looks_packaged(got[0]) && !model::looks_packaged(got[1]));
    }
}
