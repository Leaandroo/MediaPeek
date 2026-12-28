use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{BSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationInvokePattern, IUIAutomationLegacyIAccessiblePattern,
    IUIAutomationRangeValuePattern, PropertyConditionFlags_IgnoreCase, TreeScope_Descendants,
    UIA_AcceleratorKeyPropertyId, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
    UIA_DocumentControlTypeId, UIA_HyperlinkControlTypeId, UIA_InvokePatternId,
    UIA_LegacyIAccessiblePatternId, UIA_RangeValuePatternId, UIA_SliderControlTypeId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetAncestor, GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow,
    GetWindowRect, IsIconic, IsWindow, PostMessageW, SetCursorPos, WindowFromPoint, GA_ROOT,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};

pub const WM_APP_RESTORE_FOCUS: u32 = 0x8000 + 31;

/// Prevents the unpinned MediaPeek popup from auto-hiding during a brief
/// fallback click on YouTube's seek bar when GSMTC seeking is broken.
pub static SUPPRESS_DEACTIVATE_HIDE: AtomicBool = AtomicBool::new(false);

struct SuppressDeactivateGuard;

impl SuppressDeactivateGuard {
    fn acquire() -> Self {
        SUPPRESS_DEACTIVATE_HIDE.store(true, Ordering::Release);
        Self
    }
}

impl Drop for SuppressDeactivateGuard {
    fn drop(&mut self) {
        SUPPRESS_DEACTIVATE_HIDE.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct YouTubeLiveState {
    pub is_playing: Option<bool>,
    pub position_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_seek: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayPauseUiaResult {
    Invoked,
    AlreadyInDesiredState,
    NotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ButtonKind {
    PlayPause,
    Next,
    Previous,
}

struct CachedYouTubePlayer {
    hwnd: isize,
    expected_duration_secs: f64,
    play_btn: Option<IUIAutomationElement>,
    next_btn: Option<IUIAutomationElement>,
    prev_btn: Option<IUIAutomationElement>,
    slider: Option<(IUIAutomationElement, IUIAutomationRangeValuePattern)>,
    discovered_at: Instant,
}

pub struct YouTubeUiaController {
    uia: Option<IUIAutomation>,
    cache: Option<CachedYouTubePlayer>,
    last_failed_discovery: Option<(isize, Instant)>,
    last_live_read: Option<(isize, Instant, YouTubeLiveState)>,
}

impl YouTubeUiaController {
    pub fn new() -> Self {
        Self {
            uia: None,
            cache: None,
            last_failed_discovery: None,
            last_live_read: None,
        }
    }

    pub fn invalidate_cache(&mut self) {
        self.cache = None;
        self.last_failed_discovery = None;
        self.last_live_read = None;
    }

    fn ensure_uia(&mut self) -> Option<IUIAutomation> {
        if self.uia.is_none() {
            self.uia = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok() };
        }
        self.uia.clone()
    }

    fn cache_matches(&self, hwnd: isize, expected_duration_secs: f64, now: Instant) -> bool {
        let Some(ref c) = self.cache else {
            return false;
        };
        if c.hwnd != hwnd {
            return false;
        }
        if now.saturating_duration_since(c.discovered_at) > Duration::from_secs(30) {
            return false;
        }
        if expected_duration_secs >= 1.0
            && c.expected_duration_secs >= 1.0
            && (c.expected_duration_secs - expected_duration_secs).abs() > 3.0
        {
            return false;
        }
        true
    }

    /// Discovers and caches the main `#movie_player` UIA elements inside the YouTube `Document`.
    /// When `allow_wakeup` is false (periodic live read), avoids sleeping so polling stays fast.
    fn ensure_player_cached(
        &mut self,
        browser_hwnd: isize,
        expected_duration_secs: f64,
        allow_wakeup: bool,
        now: Instant,
    ) -> bool {
        if self.cache_matches(browser_hwnd, expected_duration_secs, now) {
            return true;
        }
        if !allow_wakeup {
            if let Some((failed_hwnd, t)) = self.last_failed_discovery {
                if failed_hwnd == browser_hwnd
                    && now.saturating_duration_since(t) < Duration::from_millis(1500)
                {
                    return false;
                }
            }
        }

        let Some(uia) = self.ensure_uia() else {
            return false;
        };
        let Some(root) = element_from_valid_hwnd(&uia, browser_hwnd) else {
            self.cache = None;
            return false;
        };

        let attempts = if allow_wakeup { 3 } else { 1 };
        for attempt in 0..attempts {
            if let Some(player) =
                discover_youtube_player(&uia, &root, browser_hwnd, expected_duration_secs, now)
            {
                self.cache = Some(player);
                self.last_failed_discovery = None;
                return true;
            }
            if attempt == 0 {
                poke_document_accessibility(&uia, &root);
                if allow_wakeup {
                    thread::sleep(Duration::from_millis(160));
                }
            } else if attempt == 1 && allow_wakeup {
                thread::sleep(Duration::from_millis(200));
            }
        }

        self.cache = None;
        self.last_failed_discovery = Some((browser_hwnd, now));
        false
    }

    /// Reads the live authoritative playing state, position, duration, and button
    /// availability directly from YouTube's cached player controls (< 2ms when cached).
    /// Only called when GSMTC is detected as corrupted by a YouTube hover preview.
    pub fn read_live_state(
        &mut self,
        browser_hwnd: isize,
        expected_duration_secs: f64,
        now: Instant,
    ) -> Option<YouTubeLiveState> {
        if let Some((h, t, st)) = self.last_live_read {
            if h == browser_hwnd && now.saturating_duration_since(t) < Duration::from_millis(180) {
                return Some(st);
            }
        }

        if !self.ensure_player_cached(browser_hwnd, expected_duration_secs, false, now) {
            return None;
        }

        let Some(ref player) = self.cache else {
            return None;
        };

        let mut is_playing: Option<bool> = None;
        let mut play_ok = false;
        if let Some(ref btn) = player.play_btn {
            if let Ok(name_bstr) = unsafe { btn.CurrentName() } {
                let name = name_bstr.to_string();
                if let Some(playing) = youtube_button_indicates_playing(&name) {
                    is_playing = Some(playing);
                    play_ok = true;
                }
            }
        }

        let mut position_secs: Option<f64> = None;
        let mut duration_secs: Option<f64> = None;
        let mut slider_ok = false;
        if let Some((_, ref range)) = player.slider {
            if let (Ok(val), Ok(max_val)) =
                (unsafe { range.CurrentValue() }, unsafe { range.CurrentMaximum() })
            {
                let dur_ok = max_val >= 1.0
                    && (expected_duration_secs < 1.0
                        || (max_val - expected_duration_secs).abs()
                            <= (expected_duration_secs * 0.08).max(5.0));
                if dur_ok {
                    position_secs = Some(val.clamp(0.0, max_val));
                    duration_secs = Some(max_val);
                    slider_ok = true;
                }
            }
        }

        if !play_ok && !slider_ok {
            // Cached DOM elements went stale (tab switched or navigated); drop cache cleanly.
            self.cache = None;
            self.last_live_read = None;
            return None;
        }

        let can_next = player
            .next_btn
            .as_ref()
            .map(is_visible_enabled_control)
            .unwrap_or(false);
        let can_prev = player
            .prev_btn
            .as_ref()
            .map(is_visible_enabled_control)
            .unwrap_or(false);

        let st = YouTubeLiveState {
            is_playing,
            position_secs,
            duration_secs,
            can_prev,
            can_next,
            can_seek: slider_ok,
        };
        self.last_live_read = Some((browser_hwnd, now, st));
        Some(st)
    }

    /// Invokes YouTube's `.ytp-play-button` via UI Automation without stealing focus.
    /// Checks the button's accessible label first so we never double-toggle.
    pub fn play_pause(
        &mut self,
        browser_hwnd: isize,
        expected_duration_secs: f64,
        want_pause: bool,
    ) -> PlayPauseUiaResult {
        self.last_live_read = None;
        let now = Instant::now();
        for retry in 0..2 {
            if !self.ensure_player_cached(browser_hwnd, expected_duration_secs, true, now) {
                return PlayPauseUiaResult::NotFound;
            }
            let btn = self.cache.as_ref().and_then(|c| c.play_btn.clone());
            let Some(btn) = btn else {
                self.cache = None;
                continue;
            };

            if let Ok(name_bstr) = unsafe { btn.CurrentName() } {
                let name = name_bstr.to_string();
                if let Some(currently_playing) = youtube_button_indicates_playing(&name) {
                    if want_pause && !currently_playing {
                        return PlayPauseUiaResult::AlreadyInDesiredState;
                    }
                    if !want_pause && currently_playing {
                        return PlayPauseUiaResult::AlreadyInDesiredState;
                    }
                }
                if invoke_element(&btn) {
                    return PlayPauseUiaResult::Invoked;
                }
            }
            if retry == 0 {
                self.cache = None;
            }
        }
        PlayPauseUiaResult::NotFound
    }

    /// Invokes YouTube's `.ytp-next-button` (`Shift+n`) or `.ytp-prev-button` (`Shift+p`)
    /// via UI Automation without stealing focus.
    pub fn skip(
        &mut self,
        browser_hwnd: isize,
        expected_duration_secs: f64,
        is_next: bool,
    ) -> bool {
        self.last_live_read = None;
        let now = Instant::now();
        for retry in 0..2 {
            if !self.ensure_player_cached(browser_hwnd, expected_duration_secs, true, now) {
                return false;
            }
            let btn = self.cache.as_ref().and_then(|c| {
                if is_next {
                    c.next_btn.clone()
                } else {
                    c.prev_btn.clone()
                }
            });
            let Some(btn) = btn else {
                self.cache = None;
                continue;
            };
            if is_visible_enabled_control(&btn) && invoke_element(&btn) {
                // Navigating to another video invalidates current player DOM
                self.invalidate_cache();
                return true;
            }
            if retry == 0 {
                self.cache = None;
            }
        }
        false
    }

    /// Seeks YouTube's `.ytp-progress-bar` (`role="slider"`) when GSMTC seek fails.
    /// Returns `Some(actual_pos_secs)` if the playhead moved to (or was already at) the target.
    pub fn seek(
        &mut self,
        browser_hwnd: isize,
        fraction: f32,
        expected_duration_secs: f64,
        popup_hwnd_raw: isize,
    ) -> Option<f64> {
        if expected_duration_secs < 1.0 {
            return None;
        }
        self.last_live_read = None;
        let clamped_frac = fraction.clamp(0.0, 1.0);
        let target_secs = (expected_duration_secs * clamped_frac as f64)
            .clamp(0.0, expected_duration_secs);

        let now = Instant::now();
        let mut slider_pair = None;
        for retry in 0..2 {
            if !self.ensure_player_cached(browser_hwnd, expected_duration_secs, true, now) {
                return None;
            }
            if let Some(pair) = self.cache.as_ref().and_then(|c| c.slider.clone()) {
                if unsafe { pair.1.CurrentValue() }.is_ok() {
                    slider_pair = Some(pair);
                    break;
                }
            }
            if retry == 0 {
                self.cache = None;
            }
        }
        let (slider, range) = slider_pair?;

        let before_val = unsafe { range.CurrentValue().ok() }?;
        if (before_val - target_secs).abs() <= 3.5 {
            return Some(before_val);
        }

        // 1. Pure UIA RangeValuePattern::SetValue (completely focusless)
        if unsafe { range.SetValue(target_secs) }.is_ok() {
            thread::sleep(Duration::from_millis(80));
            if let Ok(after_val) = unsafe { range.CurrentValue() } {
                if seek_reached_target(before_val, after_val, target_secs, expected_duration_secs) {
                    return Some(after_val);
                }
            }
        }

        // Compute exact screen coordinates on YouTube's main progress bar
        let rect = unsafe { slider.CurrentBoundingRectangle().ok() }?;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width < 60 || height <= 0 || height > 90 {
            return None;
        }
        let click_x = (rect.left + ((width as f64) * clamped_frac as f64).round() as i32)
            .clamp(rect.left + 2, rect.right - 2);
        let click_y = (rect.top + rect.bottom) / 2;

        // 2. Focusless PostMessage click to Chromium's render host window
        let hwnd = HWND(browser_hwnd as *mut std::ffi::c_void);
        if post_click_to_render_host(hwnd, click_x, click_y) {
            thread::sleep(Duration::from_millis(110));
            if let Ok(after_val) = unsafe { range.CurrentValue() } {
                if seek_reached_target(before_val, after_val, target_secs, expected_duration_secs) {
                    return Some(after_val);
                }
            }
        }

        // 3. Last resort: only if the progress bar pixel is visibly unobstructed on screen
        // and belongs to the target browser window (never over MediaPeek or another app).
        if !unsafe { IsIconic(hwnd) }.as_bool()
            && point_hits_browser_window(click_x, click_y, hwnd, popup_hwnd_raw)
            && click_visible_progress_bar(click_x, click_y, popup_hwnd_raw)
        {
            thread::sleep(Duration::from_millis(100));
            if let Ok(after_val) = unsafe { range.CurrentValue() } {
                if seek_reached_target(before_val, after_val, target_secs, expected_duration_secs) {
                    return Some(after_val);
                }
            }
        }

        None
    }
}

fn discover_youtube_player(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    browser_hwnd: isize,
    expected_duration_secs: f64,
    now: Instant,
) -> Option<CachedYouTubePlayer> {
    let doc = find_youtube_document(uia, root)?;
    let slider = find_youtube_seek_slider(uia, &doc, expected_duration_secs);
    let slider_rect = slider
        .as_ref()
        .and_then(|(el, _)| unsafe { el.CurrentBoundingRectangle().ok() });

    let play_btn = find_youtube_button(uia, &doc, ButtonKind::PlayPause, slider_rect);
    let next_btn = find_youtube_button(uia, &doc, ButtonKind::Next, slider_rect);
    let prev_btn = find_youtube_button(uia, &doc, ButtonKind::Previous, slider_rect);

    if play_btn.is_none() && slider.is_none() {
        return None;
    }

    Some(CachedYouTubePlayer {
        hwnd: browser_hwnd,
        expected_duration_secs,
        play_btn,
        next_btn,
        prev_btn,
        slider,
        discovered_at: now,
    })
}

fn find_youtube_document(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
) -> Option<IUIAutomationElement> {
    unsafe {
        let doc_var = VARIANT::from(UIA_DocumentControlTypeId.0);
        let doc_cond = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &doc_var)
            .ok()?;
        let docs = root.FindAll(TreeScope_Descendants, &doc_cond).ok()?;
        let len = docs.Length().unwrap_or(0);
        let mut fallback_doc: Option<IUIAutomationElement> = None;
        for i in 0..len {
            let Ok(doc) = docs.GetElement(i) else {
                continue;
            };
            let name = doc.CurrentName().map(|b| b.to_string()).unwrap_or_default();
            if name.to_lowercase().contains("youtube") {
                return Some(doc);
            }
            if fallback_doc.is_none() {
                fallback_doc = Some(doc);
            }
        }
        fallback_doc
    }
}

fn is_visible_enabled_control(elem: &IUIAutomationElement) -> bool {
    unsafe {
        let enabled = elem.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(false);
        if !enabled {
            return false;
        }
        let offscreen = elem
            .CurrentIsOffscreen()
            .map(|b| b.as_bool())
            .unwrap_or(true);
        if offscreen {
            return false;
        }
        let rect = elem.CurrentBoundingRectangle().unwrap_or_default();
        (rect.right - rect.left) >= 8 && (rect.bottom - rect.top) >= 8
    }
}

fn seek_reached_target(before_val: f64, after_val: f64, target_secs: f64, duration_secs: f64) -> bool {
    let tolerance = (duration_secs * 0.035).clamp(4.0, 14.0);
    let near_target = (after_val - target_secs).abs() <= tolerance;
    let moved = (after_val - before_val).abs() >= 1.2;
    near_target && moved
}

fn element_from_valid_hwnd(uia: &IUIAutomation, browser_hwnd: isize) -> Option<IUIAutomationElement> {
    if browser_hwnd == 0 {
        return None;
    }
    let hwnd = HWND(browser_hwnd as *mut std::ffi::c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool() {
            return None;
        }
        uia.ElementFromHandle(hwnd).ok()
    }
}

fn invoke_element(elem: &IUIAutomationElement) -> bool {
    unsafe {
        if let Ok(pattern) = elem.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
        {
            if pattern.Invoke().is_ok() {
                return true;
            }
        }
        if let Ok(legacy) =
            elem.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )
        {
            if legacy.DoDefaultAction().is_ok() {
                return true;
            }
        }
        false
    }
}

fn poke_document_accessibility(uia: &IUIAutomation, root: &IUIAutomationElement) {
    unsafe {
        let doc_val = VARIANT::from(UIA_DocumentControlTypeId.0);
        if let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &doc_val) {
            if let Ok(doc) = root.FindFirst(TreeScope_Descendants, &cond) {
                let _ = doc.CurrentName();
            }
        }
    }
}

fn build_accelerator_condition(
    uia: &IUIAutomation,
    accel: &str,
    require_button: bool,
) -> Option<IUIAutomationCondition> {
    unsafe {
        let accel_var = VARIANT::from(BSTR::from(accel));
        let accel_cond = uia
            .CreatePropertyConditionEx(
                UIA_AcceleratorKeyPropertyId,
                &accel_var,
                PropertyConditionFlags_IgnoreCase,
            )
            .ok()?;
        if require_button {
            let btn_var = VARIANT::from(UIA_ButtonControlTypeId.0);
            let btn_cond = uia
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &btn_var)
                .ok()?;
            uia.CreateAndCondition(&btn_cond, &accel_cond).ok()
        } else {
            Some(accel_cond)
        }
    }
}

fn find_youtube_button(
    uia: &IUIAutomation,
    doc: &IUIAutomationElement,
    kind: ButtonKind,
    slider_rect: Option<RECT>,
) -> Option<IUIAutomationElement> {
    let (accel, require_button) = match kind {
        ButtonKind::PlayPause => ("k", true),
        ButtonKind::Next => ("Shift+n", false),
        ButtonKind::Previous => ("Shift+p", false),
    };

    if let Some(cond) = build_accelerator_condition(uia, accel, require_button) {
        if let Ok(arr) = unsafe { doc.FindAll(TreeScope_Descendants, &cond) } {
            if let Some(best) = pick_best_button_candidate(&arr, kind, false, slider_rect) {
                return Some(best);
            }
        }
    }

    // Fallback: match by localized accessible name inside the YouTube document
    unsafe {
        let btn_var = VARIANT::from(UIA_ButtonControlTypeId.0);
        let btn_cond = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &btn_var)
            .ok()?;
        let target_cond = if matches!(kind, ButtonKind::Next | ButtonKind::Previous) {
            let link_var = VARIANT::from(UIA_HyperlinkControlTypeId.0);
            let link_cond = uia
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &link_var)
                .ok()?;
            uia.CreateOrCondition(&btn_cond, &link_cond).ok()?
        } else {
            btn_cond
        };
        if let Ok(arr) = doc.FindAll(TreeScope_Descendants, &target_cond) {
            return pick_best_button_candidate(&arr, kind, true, slider_rect);
        }
    }
    None
}

fn pick_best_button_candidate(
    arr: &windows::Win32::UI::Accessibility::IUIAutomationElementArray,
    kind: ButtonKind,
    require_name_match: bool,
    slider_rect: Option<RECT>,
) -> Option<IUIAutomationElement> {
    let len = unsafe { arr.Length().unwrap_or(0) };
    let mut best: Option<(IUIAutomationElement, i32)> = None;

    for i in 0..len {
        let Ok(elem) = (unsafe { arr.GetElement(i) }) else {
            continue;
        };
        let enabled = unsafe { elem.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true) };
        if !enabled {
            continue;
        }
        let name = unsafe { elem.CurrentName().map(|b| b.to_string()).unwrap_or_default() };
        let name_matches = match kind {
            ButtonKind::PlayPause => is_youtube_play_pause_button_name(&name),
            ButtonKind::Next => is_youtube_skip_button_name(&name, true),
            ButtonKind::Previous => is_youtube_skip_button_name(&name, false),
        };
        if require_name_match && !name_matches {
            continue;
        }

        let offscreen = unsafe {
            elem.CurrentIsOffscreen()
                .map(|b| b.as_bool())
                .unwrap_or(false)
        };
        let rect = unsafe { elem.CurrentBoundingRectangle().unwrap_or_default() };
        let w = (rect.right - rect.left).max(0);
        let h = (rect.bottom - rect.top).max(0);
        let has_box = w >= 8 && h >= 8;

        // YouTube keeps hidden prev/next links in the DOM with 0x0 size when unused.
        if matches!(kind, ButtonKind::Next | ButtonKind::Previous) && (offscreen || !has_box) {
            continue;
        }

        let mut score = 0;
        if !offscreen {
            score += 200;
        }
        if has_box {
            score += 150 + (w.min(80) + h.min(80));
        }
        if name_matches {
            score += 100;
        }

        // Strongly prefer the control bar directly anchored below the main video's progress bar
        // so we NEVER accidentally target a sidebar hover preview's controls.
        if let Some(sr) = slider_rect {
            if has_box
                && rect.top >= sr.top - 12
                && rect.top <= sr.bottom + 110
                && rect.left >= sr.left - 32
                && rect.left <= sr.left + 320
            {
                score += 600;
            }
        }

        if best.as_ref().map(|(_, bs)| score > *bs).unwrap_or(true) {
            best = Some((elem, score));
        }
    }

    best.map(|(e, _)| e)
}

fn find_youtube_seek_slider(
    uia: &IUIAutomation,
    doc: &IUIAutomationElement,
    expected_duration_secs: f64,
) -> Option<(IUIAutomationElement, IUIAutomationRangeValuePattern)> {
    unsafe {
        let slider_var = VARIANT::from(UIA_SliderControlTypeId.0);
        let slider_cond = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &slider_var)
            .ok()?;
        let arr = doc.FindAll(TreeScope_Descendants, &slider_cond).ok()?;
        let len = arr.Length().unwrap_or(0);

        let dur_tol = (expected_duration_secs * 0.08).max(5.0);
        let mut best: Option<(IUIAutomationElement, IUIAutomationRangeValuePattern, i32)> = None;

        for i in 0..len {
            let Ok(elem) = arr.GetElement(i) else {
                continue;
            };
            let Ok(range) =
                elem.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
            else {
                continue;
            };
            let max_val = range.CurrentMaximum().unwrap_or(0.0);
            if max_val < 1.0 {
                continue;
            }
            if expected_duration_secs >= 1.0 && (max_val - expected_duration_secs).abs() > dur_tol {
                continue;
            }
            let name = elem.CurrentName().map(|b| b.to_string()).unwrap_or_default();
            let low = name.to_lowercase();
            if low.contains("vol") {
                continue;
            }

            let offscreen = elem
                .CurrentIsOffscreen()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let rect = elem.CurrentBoundingRectangle().unwrap_or_default();
            let width = (rect.right - rect.left).max(0);

            let mut score = 0;
            if !offscreen {
                score += 200;
            }
            if width >= 250 {
                score += 350 + width.min(1400) / 4;
            } else if width >= 80 {
                score += 120;
            }
            if low.contains("seek")
                || low.contains("búsqueda")
                || low.contains("busqueda")
                || low.contains("progres")
                || low.contains("timeline")
                || low.contains("curseur")
                || low.contains("suchleiste")
            {
                score += 150;
            }
            if expected_duration_secs >= 1.0 && (max_val - expected_duration_secs).abs() <= 2.0 {
                score += 150;
            }

            if best.as_ref().map(|(_, _, bs)| score > *bs).unwrap_or(true) {
                best = Some((elem, range, score));
            }
        }

        best.map(|(e, r, _)| (e, r))
    }
}

struct RenderHostSearch {
    found: HWND,
}

unsafe extern "system" fn find_render_host_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut RenderHostSearch);
    let mut cls = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut cls) as usize;
    if len > 0 {
        let name = String::from_utf16_lossy(&cls[..len]);
        if name.eq_ignore_ascii_case("Chrome_RenderWidgetHostHWND")
            || name.eq_ignore_ascii_case("Intermediate D3D Window")
        {
            ctx.found = hwnd;
            if name.eq_ignore_ascii_case("Chrome_RenderWidgetHostHWND") {
                return BOOL(0);
            }
        }
    }
    BOOL(1)
}

fn find_render_host_hwnd(browser_hwnd: HWND) -> HWND {
    let mut ctx = RenderHostSearch {
        found: HWND::default(),
    };
    unsafe {
        let _ = EnumChildWindows(
            browser_hwnd,
            Some(find_render_host_cb),
            LPARAM(&mut ctx as *mut RenderHostSearch as isize),
        );
    }
    if ctx.found.is_invalid() {
        browser_hwnd
    } else {
        ctx.found
    }
}

fn post_click_to_render_host(browser_hwnd: HWND, screen_x: i32, screen_y: i32) -> bool {
    let target = find_render_host_hwnd(browser_hwnd);
    unsafe {
        let mut pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        if !ScreenToClient(target, &mut pt).as_bool() {
            return false;
        }
        let mut rc = RECT::default();
        if GetClientRect(target, &mut rc).is_err() {
            return false;
        }
        if pt.x < rc.left || pt.x > rc.right || pt.y < rc.top || pt.y > rc.bottom {
            return false;
        }
        let lp = LPARAM(((pt.x as u16 as usize) | ((pt.y as u16 as usize) << 16)) as isize);
        let _ = PostMessageW(target, WM_MOUSEMOVE, WPARAM(0), lp);
        thread::sleep(Duration::from_millis(20));
        let ok1 = PostMessageW(target, WM_LBUTTONDOWN, WPARAM(0x0001), lp).is_ok();
        thread::sleep(Duration::from_millis(15));
        let ok2 = PostMessageW(target, WM_LBUTTONUP, WPARAM(0), lp).is_ok();
        ok1 && ok2
    }
}

fn point_hits_browser_window(
    screen_x: i32,
    screen_y: i32,
    browser_hwnd: HWND,
    popup_hwnd_raw: isize,
) -> bool {
    unsafe {
        if popup_hwnd_raw != 0 {
            let popup = HWND(popup_hwnd_raw as *mut std::ffi::c_void);
            let mut prc = RECT::default();
            if GetWindowRect(popup, &mut prc).is_ok()
                && screen_x >= prc.left
                && screen_x <= prc.right
                && screen_y >= prc.top
                && screen_y <= prc.bottom
            {
                return false;
            }
        }
        let under = WindowFromPoint(POINT {
            x: screen_x,
            y: screen_y,
        });
        if under.is_invalid() {
            return false;
        }
        let root = GetAncestor(under, GA_ROOT);
        let top = if root.is_invalid() { under } else { root };
        top == browser_hwnd
    }
}

fn click_visible_progress_bar(screen_x: i32, screen_y: i32, popup_hwnd_raw: isize) -> bool {
    unsafe {
        let mut old_cursor = POINT::default();
        let have_old_cursor = GetCursorPos(&mut old_cursor).is_ok();
        let old_fg = GetForegroundWindow();
        let popup_was_fg = popup_hwnd_raw != 0 && (old_fg.0 as isize) == popup_hwnd_raw;

        let _guard = SuppressDeactivateGuard::acquire();

        if SetCursorPos(screen_x, screen_y).is_err() {
            return false;
        }
        thread::sleep(Duration::from_millis(45));

        let down = [INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_LEFTDOWN,
                    ..Default::default()
                },
            },
        }];
        let up = [INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_LEFTUP,
                    ..Default::default()
                },
            },
        }];
        let s1 = SendInput(&down, std::mem::size_of::<INPUT>() as i32);
        thread::sleep(Duration::from_millis(15));
        let s2 = SendInput(&up, std::mem::size_of::<INPUT>() as i32);

        if have_old_cursor {
            let _ = SetCursorPos(old_cursor.x, old_cursor.y);
        }
        if popup_was_fg {
            let popup = HWND(popup_hwnd_raw as *mut std::ffi::c_void);
            let _ = PostMessageW(popup, WM_APP_RESTORE_FOCUS, WPARAM(0), LPARAM(0));
            thread::sleep(Duration::from_millis(80));
        }

        s1 > 0 && s2 > 0
    }
}

/// Inspects YouTube's Play/Pause button accessible name to infer true playback state:
/// - `Some(true)` if the button says "Pause" / "Pausa" (video is playing).
/// - `Some(false)` if the button says "Play" / "Reproducir" / "Replay" (video is paused/ended).
pub(crate) fn youtube_button_indicates_playing(name: &str) -> Option<bool> {
    let low = name.trim().to_lowercase();
    if low.is_empty() {
        return None;
    }
    if low.contains("paus")
        || low.contains("一時停止")
        || low.contains("일시중지")
        || low.contains("пауза")
    {
        return Some(true);
    }
    if low.contains("play")
        || low.contains("reprodu")
        || low.contains("volver a ver")
        || low.contains("wiedergabe")
        || low.contains("riproduci")
        || low.contains("lire")
        || low.contains("再生")
        || low.contains("재생")
        || low.contains("воспроизв")
    {
        return Some(false);
    }
    None
}

pub(crate) fn is_youtube_play_pause_button_name(name: &str) -> bool {
    let low = name.trim().to_lowercase();
    if matches!(
        low.as_str(),
        "pause"
            | "pausa"
            | "pausar"
            | "play"
            | "reproducir"
            | "reproduzir"
            | "replay"
            | "volver a ver"
    ) {
        return true;
    }
    let has_k = low.contains("(k)")
        || low.ends_with(" k")
        || low.contains("teclado k")
        || low.contains("teclas k")
        || low.contains("shortcut k");
    has_k && youtube_button_indicates_playing(&low).is_some()
}

pub(crate) fn is_youtube_skip_button_name(name: &str, is_next: bool) -> bool {
    let low = name.trim().to_lowercase();
    if is_next {
        low.contains("+n)")
            || low.contains("+n ")
            || low.ends_with("+n")
            || low.contains("shift+n")
            || low.contains("mayús+n")
            || low.contains("mayus+n")
    } else {
        low.contains("+p)")
            || low.contains("+p ")
            || low.ends_with("+p")
            || low.contains("shift+p")
            || low.contains("mayús+p")
            || low.contains("mayus+p")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_youtube_button_names_and_playing_state() {
        assert_eq!(youtube_button_indicates_playing("Pausa (k)"), Some(true));
        assert_eq!(
            youtube_button_indicates_playing("Pausa teclado k"),
            Some(true)
        );
        assert_eq!(youtube_button_indicates_playing("Pause (k)"), Some(true));
        assert_eq!(
            youtube_button_indicates_playing("Reproducir teclado k"),
            Some(false)
        );
        assert_eq!(
            youtube_button_indicates_playing("Play (k)"),
            Some(false)
        );
        assert_eq!(
            youtube_button_indicates_playing("Volver a ver"),
            Some(false)
        );

        assert!(is_youtube_play_pause_button_name("Pausa teclado k"));
        assert!(is_youtube_play_pause_button_name("Reproducir (k)"));
        assert!(!is_youtube_play_pause_button_name("Siguiente (MAYÚS+N)"));
        assert!(is_youtube_skip_button_name("Siguiente (MAYÚS+N)", true));
        assert!(is_youtube_skip_button_name("Siguiente teclado MAYÚS+N", true));
        assert!(is_youtube_skip_button_name("Anterior (MAYÚS+P)", false));
    }
}
