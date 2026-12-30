//! What to capture: which monitor, or which window.
//!
//! Kept free of `#[cfg(windows)]` so the choosing rules are tested on every host; only the
//! enumeration that feeds them (`wgc`) is Windows. Off Windows the stub is the only video
//! backend and has no screen to choose from, so a non-default target is reported, not obeyed.

use anyhow::{bail, Result};

/// The capture target `[capture]` selects. The default is the primary monitor, which is what
/// this crate captured before the target existed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CaptureTarget {
    /// Index into [`ordered_monitors`]: 0 is the primary monitor.
    pub monitor: usize,
    /// A window title to capture instead of a whole monitor. Matched case-insensitively
    /// ([`pick_window`]); `None` captures the monitor.
    pub window: Option<String>,
    /// A previously verified window handle. Automatic Apex capture pins this instead of
    /// selecting another window with the same title when the capture session opens.
    pub window_id: Option<isize>,
}

impl CaptureTarget {
    /// Whether this is the primary monitor, i.e. what a configuration without `[capture]` gets.
    pub fn is_default(&self) -> bool {
        self.monitor == 0 && self.window.is_none()
    }

    /// Build from the config strings: an empty or whitespace-only window means "no window".
    pub fn from_config(monitor: usize, window: &str) -> Self {
        let window = window.trim();
        Self {
            monitor,
            window: (!window.is_empty()).then(|| window.to_string()),
            window_id: None,
        }
    }
}

/// Monitors in the order `[capture] monitor` indexes them: the primary first, the rest in
/// the order the OS enumerated them. The OS's own order does not promise the primary comes
/// first, and index 0 has to mean "primary" for a configuration to keep its old meaning.
pub fn ordered_monitors<T: Copy + PartialEq>(primary: T, enumerated: &[T]) -> Vec<T> {
    let mut out = vec![primary];
    out.extend(enumerated.iter().copied().filter(|m| *m != primary));
    out
}

/// One display the capture can target.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DisplayInfo {
    /// The index `[capture] monitor` uses for this display (0 is the primary).
    pub index: usize,
    /// The display's current mode width, in pixels. 0 when the OS would not describe the mode.
    pub width: u32,
    /// The display's current mode height, in pixels. 0 when the OS would not describe the mode.
    pub height: u32,
    /// The mode's refresh rate in Hz, or `None` when the OS does not report a real one.
    pub refresh_hz: Option<u32>,
}

/// A display's current mode, as the operating system reports it.
///
/// The rate is raw because the OS does not always report a rate at all: see
/// [`reported_refresh_rate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayMode {
    /// The mode's width in pixels.
    pub width: u32,
    /// The mode's height in pixels.
    pub height: u32,
    /// The rate the OS reports, in Hz.
    pub frequency: u32,
}

/// The highest refresh rate worth believing, in Hz.
///
/// The fastest displays that ship run at a few hundred Hz, so a driver reporting thousands of
/// them is reporting a number that means nothing. An unknown rate is honest; a wrong one is not.
pub const MAX_PLAUSIBLE_REFRESH_HZ: u32 = 1000;

/// The refresh rate a display mode reports, or `None` when it does not report a real one.
///
/// Windows answers 0 or 1 for a mode that inherits the display's default rate rather than naming
/// one, so neither is a rate a person could pick from: both are unknown, not "0 Hz" and "1 Hz".
///
/// A rate above [`MAX_PLAUSIBLE_REFRESH_HZ`] is unknown for the same reason: the number is not
/// one any display runs at.
pub fn reported_refresh_rate(frequency: u32) -> Option<u32> {
    if frequency < 2 {
        return None;
    }
    if frequency > MAX_PLAUSIBLE_REFRESH_HZ {
        return None;
    }
    Some(frequency)
}

/// The displays to report, numbered in the order `[capture] monitor` indexes them.
///
/// `modes` are the current modes in that same order, so a mode's position is its
/// [`DisplayInfo::index`]. A rate the OS did not report stays unknown here rather than being
/// guessed at.
pub fn indexed_displays(modes: &[DisplayMode]) -> Vec<DisplayInfo> {
    modes
        .iter()
        .enumerate()
        .map(|(index, mode)| DisplayInfo {
            index,
            width: mode.width,
            height: mode.height,
            refresh_hz: reported_refresh_rate(mode.frequency),
        })
        .collect()
}

/// The monitor at `index`, or an error naming how many exist.
pub fn pick_monitor<T: Copy>(monitors: &[T], index: usize) -> Result<T> {
    match monitors.get(index) {
        Some(m) => Ok(*m),
        None => bail!(
            "monitor {index} was requested, but this machine has {} (valid: 0..{})",
            monitors.len(),
            monitors.len().saturating_sub(1)
        ),
    }
}

/// The window to capture from `(handle, title)` candidates given topmost-first.
///
/// An exact title (case-insensitive) beats a substring match, so `"Notepad"` does not lose to
/// an earlier `"Notepad++ - notes"`; among equals the topmost wins. No match is an error, never
/// a fallback to the monitor: a recording of the wrong thing is worse than none.
pub fn pick_window<T: Copy>(candidates: &[(T, String)], needle: &str) -> Result<T> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        bail!("the window title to capture is empty");
    }
    let lower: Vec<String> = candidates.iter().map(|(_, t)| t.to_lowercase()).collect();
    let hit = lower
        .iter()
        .position(|t| *t == needle)
        .or_else(|| lower.iter().position(|t| t.contains(&needle)));
    match hit {
        Some(i) => Ok(candidates[i].0),
        None => bail!("no visible window has a title containing {needle:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_target_is_the_primary_monitor() {
        assert!(CaptureTarget::default().is_default());
        assert!(!CaptureTarget::from_config(1, "").is_default());
        assert!(!CaptureTarget::from_config(0, "Game").is_default());
    }

    #[test]
    fn blank_window_means_no_window() {
        assert_eq!(CaptureTarget::from_config(0, "  ").window, None);
        assert_eq!(
            CaptureTarget::from_config(0, " Game ").window.as_deref(),
            Some("Game")
        );
    }

    #[test]
    fn primary_is_index_zero_wherever_the_os_lists_it() {
        assert_eq!(ordered_monitors(2, &[1, 2, 3]), vec![2, 1, 3]);
        assert_eq!(ordered_monitors(1, &[1]), vec![1]);
    }

    #[test]
    fn out_of_range_monitor_names_the_count() {
        let err = pick_monitor(&[10, 20], 2).unwrap_err().to_string();
        assert!(err.contains("has 2"), "{err}");
        assert_eq!(pick_monitor(&[10, 20], 1).unwrap(), 20);
    }

    #[test]
    fn exact_title_beats_an_earlier_substring_and_case_is_ignored() {
        let w = vec![
            (1, "Notepad++ - notes".to_string()),
            (2, "NOTEPAD".to_string()),
        ];
        assert_eq!(pick_window(&w, "notepad").unwrap(), 2);
        assert_eq!(pick_window(&w, "notes").unwrap(), 1);
    }

    #[test]
    fn topmost_substring_wins_and_no_match_is_an_error() {
        let w = vec![(1, "Game A".to_string()), (2, "Game B".to_string())];
        assert_eq!(pick_window(&w, "game").unwrap(), 1);
        assert!(pick_window(&w, "other").is_err());
        assert!(pick_window(&w, "  ").is_err());
    }

    // --- Displays and their refresh rates ---

    #[test]
    fn a_rate_of_zero_or_one_is_not_a_rate() {
        // Windows answers 0 or 1 for a mode that inherits the display's default rate; neither is
        // a rate a person could pick from, so neither is reported as one.
        assert_eq!(reported_refresh_rate(0), None);
        assert_eq!(reported_refresh_rate(1), None);
    }

    #[test]
    fn the_rates_a_person_can_pick_from_are_reported_as_they_are() {
        assert_eq!(reported_refresh_rate(60), Some(60));
        assert_eq!(reported_refresh_rate(120), Some(120));
        assert_eq!(reported_refresh_rate(144), Some(144));
    }

    #[test]
    fn an_absurd_rate_is_unknown_rather_than_believed() {
        // A driver reporting thousands of Hz is reporting nonsense; an unknown rate is honest and
        // a wrong one is not.
        assert_eq!(reported_refresh_rate(5_000), None);
        assert_eq!(reported_refresh_rate(u32::MAX), None);
        // The ceiling itself is still a number, so it is reported.
        assert_eq!(
            reported_refresh_rate(MAX_PLAUSIBLE_REFRESH_HZ),
            Some(MAX_PLAUSIBLE_REFRESH_HZ)
        );
        // One above it is not.
        assert_eq!(reported_refresh_rate(MAX_PLAUSIBLE_REFRESH_HZ + 1), None);
    }

    #[test]
    fn the_displays_are_numbered_in_the_order_the_capture_target_indexes_them() {
        let modes = [
            DisplayMode {
                width: 3840,
                height: 2160,
                frequency: 120,
            },
            DisplayMode {
                width: 1920,
                height: 1080,
                frequency: 60,
            },
        ];
        let displays = indexed_displays(&modes);
        assert_eq!(displays.len(), 2);
        // The index is the position, which is what `[capture] monitor` means by it.
        assert_eq!(displays[0].index, 0);
        assert_eq!(displays[1].index, 1);
        assert_eq!(displays[0].width, 3840);
        assert_eq!(displays[0].height, 2160);
        assert_eq!(displays[0].refresh_hz, Some(120));
        assert_eq!(displays[1].refresh_hz, Some(60));
    }

    #[test]
    fn a_display_whose_rate_was_not_reported_stays_unknown() {
        // The mode is real; the rate was not reported, so the size is still worth having.
        let displays = indexed_displays(&[DisplayMode {
            width: 1920,
            height: 1080,
            frequency: 1,
        }]);
        assert_eq!(displays[0].width, 1920);
        assert_eq!(displays[0].refresh_hz, None);
    }

    #[test]
    fn no_displays_means_no_displays() {
        assert!(indexed_displays(&[]).is_empty());
    }
}

#[cfg(any(windows, test))]
const MAX_SOURCE_DIMENSION: u32 = 16_384;
#[cfg(any(windows, test))]
const MAX_SOURCE_PIXELS: u64 = 33_177_600;
#[cfg(any(windows, test))]
const MAX_SAMPLE_PIXELS: u64 = 2_073_600;

#[cfg(any(windows, test))]
fn valid_source_size(width: u32, height: u32) -> bool {
    if width == 0 || height == 0 || width > MAX_SOURCE_DIMENSION || height > MAX_SOURCE_DIMENSION {
        return false;
    }
    let (w, h) = (u64::from(width), u64::from(height));
    w >= h && w <= h.saturating_mul(4) && w.saturating_mul(h) <= MAX_SOURCE_PIXELS
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApexWindow {
    pub pid: u32,
    pub hwnd: isize,
    pub width: u32,
    pub height: u32,
    pub minimized: bool,
}

#[cfg(any(windows, test))]
impl ApexWindow {
    pub(crate) fn is_capturable(&self) -> bool {
        self.pid != 0
            && self.hwnd != 0
            && !self.minimized
            && self.width >= 640
            && self.height >= 360
            && valid_source_size(self.width, self.height)
    }
}

/// Select only a window owned by an Apex executable, preferring the largest valid client area.
#[cfg(any(windows, test))]
pub(crate) fn apex_pid<'a>(list: &str, windows: &'a [ApexWindow]) -> Option<&'a ApexWindow> {
    let owners = apex_owners(list);
    windows
        .iter()
        .filter(|window| owners.contains(&window.pid) && window.is_capturable())
        .max_by_key(|window| u64::from(window.width) * u64::from(window.height))
}
#[cfg(any(windows, test))]
pub(crate) fn apex_owners(list: &str) -> Vec<u32> {
    list.lines()
        .filter_map(|line| {
            let mut fields = line.split(',').map(|s| s.trim_matches('"'));
            let name = fields.next()?;
            if !["r5apex_dx12.exe", "r5apex.exe", "r5apex_dx12", "r5apex"]
                .iter()
                .any(|alias| name.eq_ignore_ascii_case(alias))
            {
                return None;
            }
            fields.next()?.parse::<u32>().ok()
        })
        .collect()
}

/// Require three unchanged polls before automatic capture starts.
#[cfg(any(windows, test))]
#[derive(Default)]
pub struct ApexTargetStability {
    candidate: Option<ApexWindow>,
    polls: u8,
}

#[cfg(any(windows, test))]
impl ApexTargetStability {
    pub fn observe(&mut self, window: Option<ApexWindow>) -> Option<ApexWindow> {
        let Some(window) = window.filter(ApexWindow::is_capturable) else {
            self.candidate = None;
            self.polls = 0;
            return None;
        };
        if self.candidate.is_some_and(|previous| {
            (previous.pid, previous.hwnd, previous.width, previous.height)
                == (window.pid, window.hwnd, window.width, window.height)
        }) {
            self.polls = self.polls.saturating_add(1);
        } else {
            self.candidate = Some(window);
            self.polls = 1;
        }
        (self.polls >= 3).then_some(window)
    }
}

/// Bound scene sampling before allocating a staging texture or output buffer.
#[cfg(any(windows, test))]
pub(crate) fn scene_sample_size(width: u32, height: u32) -> Option<(usize, usize)> {
    if !valid_source_size(width, height) {
        return None;
    }
    let (sw, sh) = (u64::from(width), u64::from(height));
    let aspect_width = 360u64.checked_mul(sw)?.checked_add(sh - 1)? / sh;
    let w = sw.clamp(640, 1440).max(aspect_width);
    let h = (sh.checked_mul(w)? / sw).max(1);
    let pixels = w.checked_mul(h)?;
    if w > 1440 || h > 1440 || pixels > MAX_SAMPLE_PIXELS {
        return None;
    }
    Some((usize::try_from(w).ok()?, usize::try_from(h).ok()?))
}

#[cfg(test)]
mod apex_tests {
    use super::*;

    fn window(pid: u32, hwnd: isize, width: u32, height: u32) -> ApexWindow {
        ApexWindow {
            pid,
            hwnd,
            width,
            height,
            minimized: false,
        }
    }

    #[test]
    fn automatic_attach_requires_a_whitelisted_process() {
        let windows = [window(2, 20, 1920, 1080), window(3, 30, 1920, 1080)];
        for alias in ["R5APEX_DX12.EXE", "r5apex.exe", "R5APEX", "r5apex_dx12"] {
            assert_eq!(
                apex_pid(&format!(r#""{alias}","3","Console""#), &windows),
                Some(&windows[1])
            );
        }
        assert_eq!(apex_pid("", &windows), None);
        assert_eq!(apex_pid(r#""browser.exe","2","Console""#, &windows), None);
    }

    #[test]
    fn automatic_attach_rejects_transition_windows_and_supports_common_aspects() {
        let mut minimized = window(3, 30, 1920, 1080);
        minimized.minimized = true;
        let list = r#""r5apex_dx12.exe","3","Console""#;
        for invalid in [
            window(3, 30, 639, 360),
            window(3, 30, 640, 359),
            window(3, 30, 0, 0),
            window(3, 30, 1920, 1),
            minimized,
        ] {
            assert_eq!(apex_pid(list, &[invalid]), None);
        }
        for valid in [
            window(3, 30, 1280, 720),
            window(3, 30, 1920, 1080),
            window(3, 30, 2560, 1440),
            window(3, 30, 1920, 1440),
            window(3, 30, 1920, 1200),
            window(3, 30, 3440, 1440),
        ] {
            assert_eq!(apex_pid(list, &[valid]), Some(&valid));
        }
    }

    #[test]
    fn automatic_attach_prefers_the_largest_valid_window() {
        let list = r#""r5apex.exe","3","Console""#;
        let windows = [window(3, 30, 640, 360), window(3, 31, 2560, 1440)];
        assert_eq!(apex_pid(list, &windows), Some(&windows[1]));
    }

    #[test]
    fn attach_waits_for_three_identical_polls_and_resets_on_changes() {
        let target = window(3, 30, 1920, 1080);
        let mut stability = ApexTargetStability::default();
        assert_eq!(stability.observe(Some(target)), None);
        assert_eq!(stability.observe(Some(target)), None);
        assert_eq!(stability.observe(Some(target)), Some(target));

        let resized = window(3, 30, 2560, 1440);
        assert_eq!(stability.observe(Some(resized)), None);
        assert_eq!(stability.observe(Some(resized)), None);
        assert_eq!(stability.observe(Some(target)), None);
        assert_eq!(stability.observe(None), None);
        assert_eq!(stability.observe(Some(target)), None);
        assert_eq!(stability.observe(Some(target)), None);
        assert_eq!(stability.observe(Some(target)), Some(target));

        assert_eq!(stability.observe(Some(window(4, 30, 1920, 1080))), None);
        assert_eq!(stability.observe(Some(window(3, 31, 1920, 1080))), None);
    }

    #[test]
    fn scene_sampling_bounds_dimensions_ratio_and_allocation() {
        for (width, height) in [
            (1280, 720),
            (1920, 1080),
            (2560, 1440),
            (1920, 1440),
            (1920, 1200),
            (3440, 1440),
            (3840, 2160),
        ] {
            let (w, h) = scene_sample_size(width, height).unwrap();
            assert!(w <= 1440 && h <= 1440 && w * h <= 2_073_600);
            assert!(w.checked_mul(h).and_then(|n| n.checked_mul(3)).is_some());
        }
        for invalid in [(0, 1080), (1920, 0), (1920, 1), (1080, 1920), (u32::MAX, 1)] {
            assert_eq!(scene_sample_size(invalid.0, invalid.1), None);
        }
        assert_eq!(scene_sample_size(7680, 4320), Some((1440, 810)));
    }
}

/// A successful process enumeration can confirm exit even when no window is
/// capturable. Failed enumerations reset the streak at the call site.
#[derive(Default)]
pub struct ExitDebounce {
    pid: Option<u32>,
    missed: u8,
}
impl ExitDebounce {
    pub fn observe(&mut self, pid: Option<u32>, present: bool) -> bool {
        if self.pid != pid || present {
            self.missed = 0;
            self.pid = pid;
        }
        if pid.is_none() {
            return true;
        }
        if present {
            return false;
        }
        self.missed += 1;
        if self.missed < 3 {
            return false;
        }
        self.missed = 0;
        true
    }
}
#[test]
fn minimized_process_and_transient_absence_do_not_confirm_exit() {
    let mut gate = ExitDebounce::default();
    let list = "\"r5apex.exe\",\"77\"";
    assert!(apex_pid(list, &[]).is_none());
    let pid = Some(77);
    assert!(!gate.observe(pid, false));
    assert!(!gate.observe(pid, apex_owners(list).contains(&77)));
    assert!(!gate.observe(pid, false));
    assert!(!gate.observe(pid, false));
    assert!(gate.observe(pid, false));
}
