//! Finds the emergency stop shortcut in the user's own key presses.
//!
//! `RegisterHotKey` matches an exact set of modifiers against the combined key
//! state, which includes the keys a macro holds or releases. A macro that holds
//! Shift, or that keeps tapping Ctrl, would make the shortcut unreachable. While
//! playback runs, this watch follows only the keys that the app did not send.

use std::{
    mem::zeroed,
    ptr::null_mut,
    sync::{mpsc, OnceLock},
    thread,
    time::Duration,
};

use parking_lot::Mutex;
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_MENU, VK_RCONTROL,
            VK_RMENU,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
            UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, WH_KEYBOARD_LL,
            WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN, WM_USER,
        },
    },
};

/// Marks keyboard input sent by this app, so the watch can tell it from the
/// user's own.
pub(crate) const OWN_INPUT_TAG: usize = 0x414D_4331;

const CTRL_KEYS: [u16; 3] = [VK_CONTROL, VK_LCONTROL, VK_RCONTROL];
const ALT_KEYS: [u16; 3] = [VK_MENU, VK_LMENU, VK_RMENU];

/// Which shortcut keys the user holds, one bit for each key in the lists above.
#[derive(Default)]
struct ShortcutKeys {
    ctrl: u8,
    alt: u8,
}

impl ShortcutKeys {
    /// Follow one key change. Returns true when it completes the shortcut.
    fn on_key(&mut self, vk: u16, down: bool) -> bool {
        for (keys, held) in [(&CTRL_KEYS, &mut self.ctrl), (&ALT_KEYS, &mut self.alt)] {
            if let Some(index) = keys.iter().position(|key| *key == vk) {
                if down {
                    *held |= 1 << index;
                } else {
                    *held &= !(1 << index);
                }
            }
        }
        vk == VK_ESCAPE && down && self.ctrl != 0 && self.alt != 0
    }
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
        let mut keys = ShortcutKeys::default();
        // Playback can start from a hotkey whose keys are still down. The
        // sided keys are enough, because the hook reports those.
        for vk in [VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU] {
            if unsafe { GetAsyncKeyState(i32::from(vk)) } < 0 {
                keys.on_key(vk, true);
            }
        }
        {
            let mut watched = watched().lock();
            if watched.is_some() {
                return Err("the emergency stop key watch is already running".into());
            }
            *watched = Some(Watched {
                keys,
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
        if ready_tx.send(Ok(GetCurrentThreadId())).is_ok() {
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {}
        }
        UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn watch_proc(code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let keyboard = *(l_param as *const KBDLLHOOKSTRUCT);
        if keyboard.dwExtraInfo != OWN_INPUT_TAG {
            let down = matches!(w_param as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            if let Some(watched) = watched().lock().as_mut() {
                // Keep an accepted shortcut from other apps. Together with a key
                // the macro holds, Windows could read it as a window switch.
                if watched.keys.on_key(keyboard.vkCode as u16, down) && (watched.on_shortcut)() {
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

    const VK_LSHIFT: u16 = 0xA0;

    #[test]
    fn shortcut_needs_ctrl_and_alt_and_ignores_other_held_keys() {
        let mut keys = ShortcutKeys::default();
        assert!(!keys.on_key(VK_ESCAPE, true));
        assert!(!keys.on_key(VK_LCONTROL, true));
        assert!(!keys.on_key(VK_ESCAPE, true));
        assert!(!keys.on_key(VK_LSHIFT, true));
        assert!(!keys.on_key(VK_RMENU, true));
        assert!(!keys.on_key(VK_ESCAPE, false));
        assert!(keys.on_key(VK_ESCAPE, true));
    }

    #[test]
    fn either_side_counts_until_the_last_one_is_released() {
        let mut keys = ShortcutKeys::default();
        keys.on_key(VK_LCONTROL, true);
        keys.on_key(VK_RCONTROL, true);
        keys.on_key(VK_LMENU, true);
        keys.on_key(VK_LCONTROL, false);
        assert!(keys.on_key(VK_ESCAPE, true));
        keys.on_key(VK_RCONTROL, false);
        assert!(!keys.on_key(VK_ESCAPE, true));
    }
}
