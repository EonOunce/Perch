//! 纸质学习的长按键（DESIGN §15.7）。
//!
//! 只装一个 `WH_KEYBOARD_LL`，只认设置里那一个虚拟键；没设置（`vk = 0`）就完全不装钩子，
//! 不监听其他按键、不注入、不拦系统快捷键。按住达到时长切换一次，松开不重复触发。
//! 钩子回调里不做文件写入——只起一个线程去走与界面命令相同的切换路径，免得拖慢系统输入。

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use perch_core::study::SessionSource;
use tauri::{AppHandle, Manager};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::probe_log;
use crate::store::SharedPrefs;

/// 注入事件（`LLKHF_INJECTED`）不算她按的键。
const LLKHF_INJECTED: u32 = 0x10;

static APP: OnceLock<AppHandle> = OnceLock::new();
static VK: AtomicU32 = AtomicU32::new(0);
static HOLD_MS: AtomicU32 = AtomicU32::new(600);
static KEYS: OnceLock<Mutex<KeyState>> = OnceLock::new();

#[derive(Default)]
struct KeyState {
    held_at: Option<u64>,
    fired: bool,
}

fn keys() -> &'static Mutex<KeyState> {
    KEYS.get_or_init(|| Mutex::new(KeyState::default()))
}

/// 装钩子。只在设置里选过键时生效；改设置要重启应用。
pub fn spawn(app: AppHandle) {
    if APP.set(app.clone()).is_err() {
        return;
    }
    let (vk, hold) = app
        .state::<SharedPrefs>()
        .with(|prefs| {
            let settings = prefs.settings();
            Ok((
                settings.study_longpress_vk,
                settings.study_longpress_hold_ms,
            ))
        })
        .unwrap_or((0, 600));
    if vk == 0 {
        probe_log::note("[study] 长按键未设置，不装钩子");
        return;
    }
    VK.store(vk, Ordering::Relaxed);
    HOLD_MS.store(hold.max(1), Ordering::Relaxed);
    std::thread::spawn(move || unsafe {
        let hook = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(hook_proc),
            GetModuleHandleW(std::ptr::null()),
            0,
        );
        if hook.is_null() {
            probe_log::note("[study] 长按键钩子安装失败，改用学习面板里的纸质开关");
            return;
        }
        probe_log::note(format!(
            "[study] 长按键已监听 VK {vk}，按住 {hold}ms 切换纸质学习"
        ));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(hook);
    });
}

fn threshold_reached(held_ms: u64, hold_ms: u32, fired: bool) -> bool {
    !fired && held_ms >= u64::from(hold_ms)
}

/// 只有「用户自己按下的、设置里那一个键」才算。注入事件是别的程序发的，不算。
fn counts_as_press(vk: u32, configured: u32, flags: u32) -> bool {
    configured != 0 && vk == configured && flags & LLKHF_INJECTED == 0
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if counts_as_press(info.vkCode, VK.load(Ordering::Relaxed), info.flags) {
            let message = wparam as u32;
            let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let up = message == WM_KEYUP || message == WM_SYSKEYUP;
            let now = unsafe { GetTickCount64() };
            let mut state = keys()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if down {
                match state.held_at {
                    None => {
                        state.held_at = Some(now);
                        state.fired = false;
                    }
                    Some(start)
                        if threshold_reached(
                            now.saturating_sub(start),
                            HOLD_MS.load(Ordering::Relaxed),
                            state.fired,
                        ) =>
                    {
                        // 按住不放时也会到点触发；之后的重复 keydown 与松开都不再触发。
                        state.fired = true;
                        drop(state);
                        fire();
                    }
                    Some(_) => {}
                }
            } else if up {
                let start = state.held_at.take();
                let fired = state.fired;
                state.fired = false;
                drop(state);
                if let Some(start) = start {
                    if threshold_reached(
                        now.saturating_sub(start),
                        HOLD_MS.load(Ordering::Relaxed),
                        fired,
                    ) {
                        fire();
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

fn fire() {
    let Some(app) = APP.get().cloned() else {
        return;
    };
    // 钩子线程只负责派发；写盘与界面刷新放到普通线程，避免拖慢系统输入。
    std::thread::spawn(move || crate::study::toggle_from_hook(&app, SessionSource::Longpress));
}

#[cfg(test)]
mod tests {
    use super::{counts_as_press, threshold_reached, LLKHF_INJECTED};

    #[test]
    fn fires_once_after_the_hold_threshold() {
        assert!(!threshold_reached(599, 600, false));
        assert!(threshold_reached(600, 600, false));
        assert!(!threshold_reached(5_000, 600, true), "已经触发过就不再重复");
    }

    #[test]
    fn only_the_configured_key_pressed_by_a_human_counts() {
        assert!(counts_as_press(120, 120, 0), "F9 是设置里选的键");
        assert!(!counts_as_press(121, 120, 0), "别的键不算");
        assert!(
            !counts_as_press(120, 120, LLKHF_INJECTED),
            "别的程序注入的 F9 不算"
        );
        assert!(!counts_as_press(0, 0, 0), "没设置就不认任何键");
    }
}
