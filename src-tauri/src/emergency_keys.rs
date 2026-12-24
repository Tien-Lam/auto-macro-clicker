//! Finds the emergency stop shortcut and the hotkeys that stop a macro in the
//! user's own key presses.
//!
//! `RegisterHotKey` matches an exact set of modifiers against the combined key
//! state, which includes the keys a macro holds or releases. A macro that holds
//! Shift, or that keeps tapping Ctrl, would make the shortcut unreachable. While
//! playback runs, this watch follows only the keys that the app did not send.

use std::{
    mem::zeroed,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

use parking_lot::{Mutex, MutexGuard};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::{
        SystemInformation::{GetTickCount, GetTickCount64},
        Threading::GetCurrentThreadId,
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_CONTROL, VK_ESCAPE,
            VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT,
            VK_RWIN, VK_SHIFT,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
            UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, PM_NOREMOVE,
            WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN, WM_USER,
        },
    },
};

use crate::trigger_runs::{HotkeyKeys, HotkeyPresses};

/// Marks keyboard input sent by this app, so the watch can tell it from the
/// user's own.
pub(crate) const OWN_INPUT_TAG: usize = 0x414D_4331;

/// Windows adds a left Ctrl press with this scan code to every AltGr press.
const ALTGR_CTRL_SCAN_CODE: u32 = 0x21D;

/// Longer than the longest keyboard repeat delay, which is about one second.
const HELD_SHORTCUT_WINDOW_MS: u64 = 1_500;

/// When the watch last kept a held shortcut from Windows, or 0.
static KEPT_SHORTCUT_AT: AtomicU64 = AtomicU64::new(0);

/// Whether this `WM_HOTKEY` is the same key press that the watch already
/// handled. Windows never saw that press, so when the watch ends while the keys
/// are still down, the next key repeat looks like a new one.
pub(crate) fn take_already_handled_press() -> bool {
    let kept_at = KEPT_SHORTCUT_AT.swap(0, Ordering::SeqCst);
    is_same_press(kept_at, unsafe { GetTickCount64() })
}

fn is_same_press(kept_at: u64, now: u64) -> bool {
    kept_at != 0 && now.saturating_sub(kept_at) < HELD_SHORTCUT_WINDOW_MS
}

const CTRL_KEYS: [u16; 3] = [VK_CONTROL, VK_LCONTROL, VK_RCONTROL];
const ALT_KEYS: [u16; 3] = [VK_MENU, VK_LMENU, VK_RMENU];
const SHIFT_KEYS: [u16; 3] = [VK_SHIFT, VK_LSHIFT, VK_RSHIFT];
const WIN_KEYS: [u16; 2] = [VK_LWIN, VK_RWIN];

/// The modifiers that Windows compares with a hotkey. They include the keys that
/// a macro holds.
fn windows_modifiers() -> u32 {
    let is_down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
    modifier_bits(
        is_down(VK_CONTROL),
        is_down(VK_MENU),
        is_down(VK_SHIFT),
        is_down(VK_LWIN) || is_down(VK_RWIN),
    )
}

fn modifier_bits(ctrl: bool, alt: bool, shift: bool, win: bool) -> u32 {
    [
        (ctrl, MOD_CONTROL),
        (alt, MOD_ALT),
        (shift, MOD_SHIFT),
        (win, MOD_WIN),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .fold(0, |bits, (_, bit)| bits | bit)
}

/// Which modifiers the user holds, one bit for each key in the lists above.
#[derive(Default)]
struct ShortcutKeys {
    ctrl: u8,
    alt: u8,
    shift: u8,
    win: u8,
    /// The Esc press that completed the shortcut has not been released yet.
    esc_handled: bool,
}

#[derive(Debug, PartialEq)]
enum KeyChange {
    Other,
    Shortcut,
    ShortcutRepeat,
}

impl ShortcutKeys {
    fn on_key(&mut self, vk: u16, down: bool) -> KeyChange {
        for (keys, held) in [
            (&CTRL_KEYS[..], &mut self.ctrl),
            (&ALT_KEYS, &mut self.alt),
            (&SHIFT_KEYS, &mut self.shift),
            (&WIN_KEYS, &mut self.win),
        ] {
            if let Some(index) = keys.iter().position(|key| *key == vk) {
                if down {
                    *held |= 1 << index;
                } else {
                    *held &= !(1 << index);
                }
            }
        }
        if vk != VK_ESCAPE {
            return KeyChange::Other;
        }
        if !down {
            self.esc_handled = false;
            return KeyChange::Other;
        }
        if self.esc_handled {
            return KeyChange::ShortcutRepeat;
        }
        if self.ctrl == 0 || self.alt == 0 {
            return KeyChange::Other;
        }
        self.esc_handled = true;
        KeyChange::Shortcut
    }

    fn modifiers(&self) -> u32 {
        modifier_bits(
            self.ctrl != 0,
            self.alt != 0,
            self.shift != 0,
            self.win != 0,
        )
    }
}

/// Longer than a normal tap on a key.
const KEPT_KEY_RELEASE_LIMIT: Duration = Duration::from_millis(300);

/// Shared by the hotkey thread and the key watch.
static HOTKEY_PRESSES: Mutex<HotkeyPresses> = Mutex::new(HotkeyPresses::new());

pub(crate) fn hotkey_presses() -> MutexGuard<'static, HotkeyPresses> {
    HOTKEY_PRESSES.lock()
}

/// Hotkeys that run a macro while they are held. Windows' own key state mixes
/// in the keys that the macro sends, so it can miss the user's release.
static HELD_HOTKEYS: Mutex<Vec<(u32, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

/// Sets `ended` when the user releases the key while a macro runs.
pub(crate) fn end_on_release(vk: u32, ended: Arc<AtomicBool>) {
    let mut held = HELD_HOTKEYS.lock();
    held.retain(|(_, ended)| !ended.load(Ordering::SeqCst));
    held.push((vk, ended));
}

fn on_user_release(vk: u32) {
    hotkey_presses().on_user_release(vk);
    HELD_HOTKEYS.lock().retain(|(held, ended)| {
        if *held == vk {
            ended.store(true, Ordering::SeqCst);
        }
        *held != vk
    });
}

/// How long after a macro's key press Windows may still report it as a hotkey.
const OWN_HOTKEY_WINDOW_MS: u32 = 500;

/// When this app last pressed each key. A press by the user removes the entry.
static OWN_PRESSES: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// Windows treats a key that a macro sends like one that the user pressed, so a
/// macro that sends its own hotkey would start itself again.
pub(crate) fn note_own_press(vk: u32) {
    record_press(vk, Some(unsafe { GetTickCount() }));
}

fn record_press(vk: u32, sent_at: Option<u32>) {
    let mut presses = OWN_PRESSES.lock();
    presses.retain(|(pressed, _)| *pressed != vk);
    if let Some(sent_at) = sent_at {
        presses.push((vk, sent_at));
    }
}

/// Whether the hotkey press at this message time was sent by this app.
pub(crate) fn is_own_press(vk: u32, message_time: u32) -> bool {
    OWN_PRESSES.lock().iter().any(|(pressed, sent_at)| {
        // The two clocks can differ by one tick.
        *pressed == vk && message_time.wrapping_sub(sent_at.wrapping_sub(16)) < OWN_HOTKEY_WINDOW_MS
    })
}

/// The key of the last input that a macro sent, if that was a key press.
static LAST_SENT_PRESS: Mutex<Option<u32>> = Mutex::new(None);

pub(crate) fn last_sent_press() -> Option<u32> {
    *LAST_SENT_PRESS.lock()
}

/// Must be called before input other than a release is sent. The key watch sets
/// the key again when it sees the press.
pub(crate) fn forget_last_sent_press() {
    *LAST_SENT_PRESS.lock() = None;
}

/// Far longer than a hotkey press can wait to be read.
const STALE_PRESS_WINDOW_MS: u32 = 10_000;

/// When the last safety stop finished.
static STOPPED_AT: Mutex<Option<u32>> = Mutex::new(None);

/// Must be called before hotkeys are accepted again after a safety stop.
pub(crate) fn note_safety_stop() {
    *STOPPED_AT.lock() = Some(unsafe { GetTickCount() });
}

/// Whether a hotkey press at this message time was still waiting to be read
/// when the last safety stop finished. Such a press must not start a macro.
pub(crate) fn is_from_before_stop(message_time: u32) -> bool {
    STOPPED_AT
        .lock()
        .is_some_and(|stopped_at| is_stale_press(stopped_at, message_time))
}

fn is_stale_press(stopped_at: u32, message_time: u32) -> bool {
    stopped_at.wrapping_sub(message_time) < STALE_PRESS_WINDOW_MS
}

struct Watched {
    keys: ShortcutKeys,
    /// Returns whether the stop was accepted.
    on_shortcut: Box<dyn Fn() -> bool + Send>,
}

fn watched() -> &'static Mutex<Option<Watched>> {
    static WATCHED: OnceLock<Mutex<Option<Watched>>> = OnceLock::new();
    WATCHED.get_or_init(|| Mutex::new(None))
}

/// Watches for the shortcut until it is dropped. Only one can exist at a time.
pub(crate) struct EmergencyKeyWatch {
    thread_id: u32,
    join: Option<thread::JoinHandle<()>>,
}

impl EmergencyKeyWatch {
    pub(crate) fn start(on_shortcut: impl Fn() -> bool + Send + 'static) -> Result<Self, String> {
        {
            let mut watched = watched().lock();
            if watched.is_some() {
                return Err("the emergency stop key watch is already running".into());
            }
            KEPT_SHORTCUT_AT.store(0, Ordering::SeqCst);
            forget_last_sent_press();
            hotkey_presses().forget_kept_keys();
            *watched = Some(Watched {
                keys: ShortcutKeys::default(),
                on_shortcut: Box::new(on_shortcut),
            });
        }

        let (ready_tx, ready_rx) = mpsc::channel();
        let join = thread::spawn(move || run_watch(ready_tx));
        let result = ready_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or_else(
                |_| Err("timed out while starting the emergency stop key watch".into()),
            );
        match result {
            Ok(thread_id) => Ok(Self {
                thread_id,
                join: Some(join),
            }),
            Err(error) => {
                *watched().lock() = None;
                Err(error)
            }
        }
    }
}

impl EmergencyKeyWatch {
    /// Ends the watch after a run. If a key that Windows never saw is still down,
    /// this first waits for its release, which only the watch can see. Without
    /// that, the next tap on the key could be taken for a repeat. An emergency
    /// stop does not wait.
    pub(crate) fn finish(self, emergency_stopped: impl Fn() -> bool) {
        let deadline = Instant::now() + KEPT_KEY_RELEASE_LIMIT;
        while !emergency_stopped() && hotkey_presses().has_kept_key() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for EmergencyKeyWatch {
    fn drop(&mut self) {
        let posted = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } != 0;
        if let Some(join) = self.join.take() {
            if posted || join.is_finished() {
                let _ = join.join();
            }
        }
        *watched().lock() = None;
    }
}

fn run_watch(ready_tx: mpsc::Sender<Result<u32, String>>) {
    unsafe {
        // Create the message queue first, so that the quit message cannot be lost.
        let mut message = zeroed::<MSG>();
        PeekMessageW(&mut message, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(watch_proc), null_mut(), 0);
        if hook.is_null() {
            let _ = ready_tx.send(Err(format!(
                "the emergency stop key watch could not start: {}",
                std::io::Error::last_os_error()
            )));
            return;
        }
        // Playback can start from a hotkey whose keys are still down. The hook is
        // only called while this thread reads messages, so no change is missed
        // between this and the loop below. The hook reports sided keys.
        if let Some(watched) = watched().lock().as_mut() {
            for vk in [
                VK_LCONTROL,
                VK_RCONTROL,
                VK_LMENU,
                VK_RMENU,
                VK_LSHIFT,
                VK_RSHIFT,
                VK_LWIN,
                VK_RWIN,
            ] {
                if GetAsyncKeyState(i32::from(vk)) < 0 {
                    watched.keys.on_key(vk, true);
                }
            }
        }
        if ready_tx.send(Ok(GetCurrentThreadId())).is_ok() {
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {}
        }
        UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn watch_proc(code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let keyboard = *(l_param as *const KBDLLHOOKSTRUCT);
        // The Ctrl that Windows adds to a macro's AltGr does not carry the tag.
        let macro_altgr =
            keyboard.scanCode == ALTGR_CTRL_SCAN_CODE && keyboard.flags & LLKHF_INJECTED != 0;
        let down = matches!(w_param as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if keyboard.dwExtraInfo == OWN_INPUT_TAG {
            // The hook sees the key that the current layout gives a scan code.
            if down {
                note_own_press(keyboard.vkCode);
                *LAST_SENT_PRESS.lock() = Some(keyboard.vkCode);
            }
            hotkey_presses().distrust_key_state(keyboard.vkCode, Instant::now());
        } else if !macro_altgr {
            if down {
                record_press(keyboard.vkCode, None);
            } else {
                on_user_release(keyboard.vkCode);
            }
            if let Some(watched) = watched().lock().as_mut() {
                // Keep an accepted shortcut from other apps. Together with a key
                // the macro holds, Windows could read it as a window switch.
                let keep = match watched.keys.on_key(keyboard.vkCode as u16, down) {
                    KeyChange::Other => false,
                    KeyChange::Shortcut => (watched.on_shortcut)(),
                    KeyChange::ShortcutRepeat => true,
                };
                if keep {
                    KEPT_SHORTCUT_AT.store(GetTickCount64(), Ordering::SeqCst);
                    return 1;
                }
                if keyboard.vkCode as u16 == VK_ESCAPE && !down {
                    KEPT_SHORTCUT_AT.store(0, Ordering::SeqCst);
                }
                let keys = HotkeyKeys {
                    vk: keyboard.vkCode,
                    modifiers: watched.keys.modifiers(),
                };
                if down
                    && hotkey_presses().on_user_down(
                        keys,
                        windows_modifiers(),
                        keyboard.time,
                        Instant::now(),
                    )
                {
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(null_mut(), code, w_param, l_param)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keys: &mut ShortcutKeys, vk: u16) -> KeyChange {
        keys.on_key(vk, true)
    }

    #[test]
    fn shortcut_needs_ctrl_and_alt_and_ignores_other_held_keys() {
        let mut keys = ShortcutKeys::default();
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::Other);
        keys.on_key(VK_LCONTROL, true);
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::Other);
        keys.on_key(VK_LSHIFT, true);
        keys.on_key(VK_RMENU, true);
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::Shortcut);
    }

    #[test]
    fn either_side_counts_until_the_last_one_is_released() {
        let mut keys = ShortcutKeys::default();
        keys.on_key(VK_LCONTROL, true);
        keys.on_key(VK_RCONTROL, true);
        keys.on_key(VK_LMENU, true);
        keys.on_key(VK_LCONTROL, false);
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::Shortcut);
        keys.on_key(VK_ESCAPE, false);
        keys.on_key(VK_RCONTROL, false);
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::Other);
    }

    #[test]
    fn holding_the_shortcut_counts_once_until_escape_is_released() {
        let mut keys = ShortcutKeys::default();
        keys.on_key(VK_LCONTROL, true);
        keys.on_key(VK_LMENU, true);
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::Shortcut);
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::ShortcutRepeat);
        keys.on_key(VK_LCONTROL, false);
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::ShortcutRepeat);
        keys.on_key(VK_ESCAPE, false);
        keys.on_key(VK_LCONTROL, true);
        assert_eq!(press(&mut keys, VK_ESCAPE), KeyChange::Shortcut);
    }

    #[test]
    fn follows_every_modifier_that_the_user_holds() {
        let mut keys = ShortcutKeys::default();
        for vk in [VK_LSHIFT, VK_RSHIFT, VK_RWIN, VK_LCONTROL, VK_RMENU] {
            keys.on_key(vk, true);
        }
        assert_eq!(
            keys.modifiers(),
            MOD_SHIFT | MOD_WIN | MOD_CONTROL | MOD_ALT
        );
        for vk in [VK_LSHIFT, VK_RWIN, VK_LCONTROL, VK_RMENU] {
            keys.on_key(vk, false);
        }
        assert_eq!(keys.modifiers(), MOD_SHIFT);
    }

    #[test]
    fn only_a_press_the_app_sent_is_kept_from_starting_a_macro() {
        const VK: u32 = 0xEA;
        assert!(!is_own_press(VK, 1_000));
        record_press(VK, Some(1_000));
        assert!(is_own_press(VK, 1_000));
        assert!(is_own_press(VK, 1_100));
        assert!(!is_own_press(VK + 1, 1_100));
        assert!(!is_own_press(VK, 1_000 + OWN_HOTKEY_WINDOW_MS));
        // The tick count starts again after 49.7 days.
        record_press(VK, Some(u32::MAX));
        assert!(is_own_press(VK, 20));
        record_press(VK, None);
        assert!(!is_own_press(VK, 20));
    }

    #[test]
    fn press_from_before_a_safety_stop_is_stale() {
        assert!(is_stale_press(1_000, 990));
        assert!(is_stale_press(1_000, 1_000));
        assert!(!is_stale_press(1_000, 1_001));
        // The tick count starts again after 49.7 days.
        assert!(is_stale_press(5, u32::MAX));
        assert!(!is_stale_press(u32::MAX, 5));
    }

    #[test]
    fn user_release_ends_only_the_hold_on_that_key() {
        let [first, second] = [(); 2].map(|()| Arc::new(AtomicBool::new(false)));
        end_on_release(0xE8, first.clone());
        end_on_release(0xE9, second.clone());
        on_user_release(0xE8);
        assert!(first.load(Ordering::SeqCst));
        assert!(!second.load(Ordering::SeqCst));
        on_user_release(0xE9);
        assert!(second.load(Ordering::SeqCst));
    }

    #[test]
    fn only_a_recent_kept_press_counts_as_the_same_one() {
        assert!(!is_same_press(0, 10));
        assert!(is_same_press(1_000, 2_000));
        assert!(!is_same_press(1_000, 1_000 + HELD_SHORTCUT_WINDOW_MS));
    }
}
