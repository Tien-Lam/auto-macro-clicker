use std::{
    collections::HashMap,
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};

use gilrs::{EventType, Gilrs};
use parking_lot::RwLock;
use tauri::{AppHandle, Emitter};

use crate::model::{GamepadInfo, MacroProfile, TriggerFired, TriggerSpec};

#[derive(Clone)]
pub struct TriggerRuntime {
    hotkeys: HotkeyRuntime,
    gamepads: GamepadRuntime,
}

impl TriggerRuntime {
    pub fn new(app: AppHandle) -> Self {
        Self {
            hotkeys: HotkeyRuntime::new(app.clone()),
            gamepads: GamepadRuntime::new(app),
        }
    }

    pub fn refresh(&self, macros: &[MacroProfile]) -> Result<(), String> {
        let mut hotkeys = Vec::new();
        let mut gamepads = Vec::new();

        for macro_profile in macros {
            match &macro_profile.trigger {
                TriggerSpec::Hotkey { combo } if !combo.trim().is_empty() => {
                    hotkeys.push(HotkeyBinding {
                        macro_id: macro_profile.id.clone(),
                        combo: combo.clone(),
                    });
                }
                TriggerSpec::GamepadButton { device, button } if !button.trim().is_empty() => {
                    gamepads.push(GamepadBinding {
                        macro_id: macro_profile.id.clone(),
                        device: device.clone(),
                        button: button.clone(),
                    });
                }
                _ => {}
            }
        }

        self.hotkeys.refresh(hotkeys)?;
        self.gamepads.refresh(gamepads);
        Ok(())
    }

    pub fn list_gamepads(&self) -> Vec<GamepadInfo> {
        self.gamepads.list_gamepads()
    }
}

#[derive(Clone)]
struct HotkeyBinding {
    macro_id: String,
    combo: String,
}

#[derive(Clone)]
struct GamepadBinding {
    macro_id: String,
    device: Option<String>,
    button: String,
}

#[derive(Clone)]
struct GamepadRuntime {
    bindings: Arc<RwLock<Vec<GamepadBinding>>>,
    devices: Arc<RwLock<Vec<GamepadInfo>>>,
}

impl GamepadRuntime {
    fn new(app: AppHandle) -> Self {
        let runtime = Self {
            bindings: Arc::new(RwLock::new(Vec::new())),
            devices: Arc::new(RwLock::new(Vec::new())),
        };

        spawn_gamepad_thread(app, runtime.bindings.clone(), runtime.devices.clone());
        runtime
    }

    fn refresh(&self, bindings: Vec<GamepadBinding>) {
        *self.bindings.write() = bindings;
    }

    fn list_gamepads(&self) -> Vec<GamepadInfo> {
        self.devices.read().clone()
    }
}

fn spawn_gamepad_thread(
    app: AppHandle,
    bindings: Arc<RwLock<Vec<GamepadBinding>>>,
    devices: Arc<RwLock<Vec<GamepadInfo>>>,
) {
    thread::spawn(move || {
        let mut gilrs = match Gilrs::new() {
            Ok(gilrs) => gilrs,
            Err(error) => {
                let _ = app.emit("error", format!("gamepad support unavailable: {error}"));
                return;
            }
        };
        let mut last_device_refresh = Instant::now() - Duration::from_secs(10);

        loop {
            if last_device_refresh.elapsed() >= Duration::from_secs(2) {
                let next_devices = gilrs
                    .gamepads()
                    .map(|(id, gamepad)| GamepadInfo {
                        id: format!("{id:?}"),
                        name: gamepad.name().to_string(),
                        power: Some(format!("{:?}", gamepad.power_info())),
                    })
                    .collect();
                *devices.write() = next_devices;
                last_device_refresh = Instant::now();
            }

            while let Some(event) = gilrs.next_event() {
                if let EventType::ButtonPressed(button, _) = event.event {
                    let button_name = format!("{button:?}");
                    let device_id = format!("{:?}", event.id);
                    let device_name = gilrs.gamepad(event.id).name().to_string();
                    let bindings = bindings.read().clone();

                    for binding in bindings {
                        let device_matches = binding.device.as_ref().is_none_or(|expected| {
                            expected == &device_id || expected == &device_name
                        });
                        if device_matches && binding.button.eq_ignore_ascii_case(&button_name) {
                            let _ = app.emit(
                                "trigger:fired",
                                TriggerFired {
                                    macro_id: binding.macro_id,
                                    source: format!("gamepad:{button_name}"),
                                },
                            );
                        }
                    }
                }
            }

            thread::sleep(Duration::from_millis(16));
        }
    });
}

#[cfg(windows)]
#[derive(Clone)]
struct HotkeyRuntime {
    tx: mpsc::Sender<HotkeyCommand>,
}

#[cfg(windows)]
enum HotkeyCommand {
    Refresh(Vec<HotkeyBinding>, mpsc::Sender<Result<(), String>>),
}

#[cfg(windows)]
impl HotkeyRuntime {
    fn new(app: AppHandle) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || hotkey_thread(app, rx));
        Self { tx }
    }

    fn refresh(&self, bindings: Vec<HotkeyBinding>) -> Result<(), String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(HotkeyCommand::Refresh(bindings, reply_tx))
            .map_err(|error| format!("failed to update hotkeys: {error}"))?;
        reply_rx
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "timed out while updating hotkeys".to_string())?
    }
}

#[cfg(not(windows))]
#[derive(Clone)]
struct HotkeyRuntime;

#[cfg(not(windows))]
impl HotkeyRuntime {
    fn new(_app: AppHandle) -> Self {
        Self
    }

    fn refresh(&self, _bindings: Vec<HotkeyBinding>) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(windows)]
fn hotkey_thread(app: AppHandle, rx: mpsc::Receiver<HotkeyCommand>) {
    use std::{mem::zeroed, ptr::null_mut};
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey},
        WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_NOREMOVE, PM_REMOVE,
            WM_HOTKEY, WM_USER,
        },
    };

    unsafe {
        let mut queue_msg = zeroed::<MSG>();
        PeekMessageW(&mut queue_msg, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
    }

    let mut registered: HashMap<i32, HotkeyBinding> = HashMap::new();
    let mut next_id = 1000i32;

    loop {
        while let Ok(command) = rx.try_recv() {
            match command {
                HotkeyCommand::Refresh(bindings, reply_tx) => {
                    let mut errors = Vec::new();
                    let mut parsed_bindings = Vec::new();
                    for binding in bindings {
                        match parse_hotkey(&binding.combo) {
                            Ok(parsed) => parsed_bindings.push((binding, parsed)),
                            Err(error) => errors.push(format!("{} ({error})", binding.combo)),
                        }
                    }

                    if !errors.is_empty() {
                        let _ = reply_tx.send(Err(format!(
                            "some hotkeys could not be registered: {}",
                            errors.join(", ")
                        )));
                        continue;
                    }

                    let old_bindings = registered.values().cloned().collect::<Vec<_>>();
                    unsafe {
                        for id in registered.keys().copied().collect::<Vec<_>>() {
                            UnregisterHotKey(null_mut(), id);
                        }
                    }
                    registered.clear();

                    for (binding, parsed) in parsed_bindings {
                        unsafe {
                            let id = next_id;
                            next_id += 1;
                            if RegisterHotKey(null_mut(), id, parsed.modifiers, parsed.vk) == 0 {
                                errors.push(format!(
                                    "{} ({})",
                                    binding.combo,
                                    std::io::Error::last_os_error()
                                ));
                            } else {
                                registered.insert(id, binding);
                            }
                        }
                    }

                    if errors.is_empty() {
                        let _ = reply_tx.send(Ok(()));
                    } else {
                        unsafe {
                            for id in registered.keys().copied().collect::<Vec<_>>() {
                                UnregisterHotKey(null_mut(), id);
                            }
                        }
                        registered.clear();

                        for binding in old_bindings {
                            if let Ok(parsed) = parse_hotkey(&binding.combo) {
                                unsafe {
                                    let id = next_id;
                                    next_id += 1;
                                    if RegisterHotKey(null_mut(), id, parsed.modifiers, parsed.vk)
                                        != 0
                                    {
                                        registered.insert(id, binding);
                                    }
                                }
                            }
                        }

                        let _ = reply_tx.send(Err(format!(
                            "some hotkeys could not be registered: {}",
                            errors.join(", ")
                        )));
                    }
                }
            }
        }

        unsafe {
            let mut msg = zeroed::<MSG>();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_HOTKEY {
                    let id = msg.wParam as i32;
                    if let Some(binding) = registered.get(&id) {
                        let _ = app.emit(
                            "trigger:fired",
                            TriggerFired {
                                macro_id: binding.macro_id.clone(),
                                source: format!("hotkey:{}", binding.combo),
                            },
                        );
                    }
                } else {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }

        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
struct ParsedHotkey {
    modifiers: u32,
    vk: u32,
}

#[cfg(windows)]
fn parse_hotkey(combo: &str) -> Result<ParsedHotkey, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    let mut modifiers = MOD_NOREPEAT;
    let mut key = None;

    for part in combo
        .split('+')
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
    {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= MOD_CONTROL,
            "alt" | "option" => modifiers |= MOD_ALT,
            "shift" => modifiers |= MOD_SHIFT,
            "win" | "windows" | "meta" | "cmd" | "command" => modifiers |= MOD_WIN,
            other => {
                if key.replace(parse_vk(other)?).is_some() {
                    return Err("hotkey must contain only one non-modifier key".into());
                }
            }
        }
    }

    let Some(vk) = key else {
        return Err("hotkey must include a key".into());
    };

    Ok(ParsedHotkey { modifiers, vk })
}

#[cfg(windows)]
fn parse_vk(key: &str) -> Result<u32, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    if key.len() == 1 {
        let ch = key.chars().next().unwrap().to_ascii_uppercase();
        if ch.is_ascii_alphanumeric() {
            return Ok(ch as u32);
        }
    }

    if let Some(number) = key
        .strip_prefix('f')
        .and_then(|item| item.parse::<u32>().ok())
    {
        if (1..=24).contains(&number) {
            return Ok(VK_F1 as u32 + number - 1);
        }
    }

    match key {
        "escape" | "esc" => Ok(VK_ESCAPE as u32),
        "space" => Ok(VK_SPACE as u32),
        "enter" | "return" => Ok(VK_RETURN as u32),
        "tab" => Ok(VK_TAB as u32),
        "backspace" => Ok(VK_BACK as u32),
        "delete" | "del" => Ok(VK_DELETE as u32),
        "insert" | "ins" => Ok(VK_INSERT as u32),
        "home" => Ok(VK_HOME as u32),
        "end" => Ok(VK_END as u32),
        "pageup" | "pgup" => Ok(VK_PRIOR as u32),
        "pagedown" | "pgdn" => Ok(VK_NEXT as u32),
        "left" => Ok(VK_LEFT as u32),
        "right" => Ok(VK_RIGHT as u32),
        "up" => Ok(VK_UP as u32),
        "down" => Ok(VK_DOWN as u32),
        _ => Err(format!("unsupported hotkey key '{key}'")),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn parses_common_hotkey() {
        let parsed = parse_hotkey("Ctrl+Alt+P").unwrap();
        assert_eq!(parsed.vk, 'P' as u32);
        assert_ne!(parsed.modifiers, 0);
    }

    #[test]
    fn rejects_multiple_keys() {
        assert!(parse_hotkey("Ctrl+A+B").is_err());
    }
}
