//! 低级键盘钩子、CapsLock 状态机驱动、按键注入与长按定时器。
//! 回调内只做内存操作与原子计数;日志一律走 `log::defer_*`。

use crate::*;
use crate::diag::*;

// ---------- 键盘钩子 ----------

/// 最近一次非 CapsLock 按下的 vk(识别键盘自动重复导致的取消)
pub(crate) static LAST_OTHER_VK: AtomicU32 = AtomicU32::new(0);

/// 排除程序列表是否命中当前前景进程;列表为空时直接返回 false(不查窗口)。
/// 注意:本函数在低级键盘钩子回调内执行,返回前不能做文件 I/O。
pub(crate) fn is_excluded_process() -> bool {
    let list = EXCLUDE_PROCESSES.lock();
    if list.is_empty() {
        return false;
    }
    match foreground_exe_name() {
        Some(exe) => {
            let hit = config::is_excluded(&exe, &list);
            if hit {
                log::defer_info(format!("[hook] 前景进程 {exe} 命中排除列表,CapsLock 直通"));
            }
            hit
        }
        None => {
            // 提权/受保护进程可能连查询都拿不到;节流到每分钟一条
            let now = now_tick();
            let last = LAST_EXCL_WARN_TICK.load(Ordering::Relaxed);
            if now.saturating_sub(last) >= 60_000
                && LAST_EXCL_WARN_TICK
                    .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                log::defer_warn(
                    "[hook] 排除列表已配置,但无法读取前景进程(可能为提权/受保护进程),本次未排除"
                        .to_string(),
                );
            }
            false
        }
    }
}

/// 前景窗口所属进程的 exe 文件名(小写),查询失败返回 None。
/// 键盘输入目标即前景窗口,仅用于钩子回调判断按键归属进程。
pub(crate) fn foreground_exe_name() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..size as usize]);
        std::path::Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
    }
}

/// 低级键盘钩子回调。返回 1 表示吞掉该事件。
///
/// 回调内只做内存操作与原子计数;任何需要落盘的日志都走 `log::defer_*`,
/// 由看门狗/后台线程写入文件——低级钩子回调超过 LowLevelHooksTimeout(默认 300ms)
/// 会被 Windows 静默摘除,表现正是「托盘还在但 CapsLock 失效」。
pub(crate) unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let started = now_tick();
    let mut vk = 0u32;
    let mut is_caps = false;
    let mut excluded = false;
    let mut swallow = false;

    if code == HC_ACTION as i32 {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        vk = kb.vkCode;

        // 我们注入的事件带 LLKHF_INJECTED,直接放行,避免递归
        if kb.flags & LLKHF_INJECTED == 0 {
            HOOK_CALLS.fetch_add(1, Ordering::Relaxed);
            LAST_HOOK_TICK.store(started, Ordering::Relaxed);
            is_caps = kb.vkCode == VK_CAPITAL as u32;
            // 排除程序:CapsLock 恢复原始行为,不进入状态机、不吞事件
            excluded = is_caps && is_excluded_process();
            if excluded {
                EXCLUDED_CAPS_COUNT.fetch_add(1, Ordering::Relaxed);
                // 系统会按原生行为翻转 CapsLock,巡检时用于区分「直通」与「钩子失效」
                NATIVE_CAPS_PASS.store(true, Ordering::Relaxed);
            } else {
                let action = match wparam as u32 {
                    WM_KEYDOWN | WM_SYSKEYDOWN => on_key_down(kb.vkCode),
                    WM_KEYUP | WM_SYSKEYUP => on_key_up(kb.vkCode),
                    _ => None,
                };

                if is_caps {
                    // 吞噬 CapsLock 的原始事件,防止系统默认切换大小写
                    if let Some(act) = action {
                        execute(act);
                    }
                    swallow = true;
                }
            }
        }
    }

    let elapsed = now_tick().saturating_sub(started);
    if elapsed > 0 {
        MAX_HOOK_MS.fetch_max(elapsed, Ordering::Relaxed);
    }
    if elapsed >= SLOW_HOOK_MS {
        SLOW_HOOK_COUNT.fetch_add(1, Ordering::Relaxed);
        log::defer_warn(format!(
            "[hook] 回调耗时 {elapsed}ms(vk=0x{vk:X} caps={is_caps} excluded={excluded}),接近系统 LowLevelHooksTimeout(默认 300ms),可能导致钩子被摘除"
        ));
    }

    if swallow {
        return 1;
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// 任意键按下(不含 CapsLock 本身)
pub(crate) fn on_key_down(vk: u32) -> Option<Action> {
    if vk == VK_CAPITAL as u32 {
        CAPS_DOWNS.fetch_add(1, Ordering::Relaxed);
        let mut w = WATCHER.lock();
        let before = w.state();
        if w.on_caps_down() {
            HOLD_START_TICK.store(now_tick(), Ordering::Relaxed);
            log::defer_info(format!("[hook] CapsLock 按下 state={before:?} -> Held"));
            arm_timer();
        } else {
            // 自动重复的 keydown:保持计时不变,记录状态便于排查卡死
            log::defer_info(format!("[hook] CapsLock 重复按下 state={before:?},忽略"));
        }
        None
    } else {
        OTHER_KEY_DOWNS.fetch_add(1, Ordering::Relaxed);
        let prev_vk = LAST_OTHER_VK.swap(vk, Ordering::Relaxed);
        let mut w = WATCHER.lock();
        let before = w.state();
        if w.on_other_key() {
            CANCELLED_COUNT.fetch_add(1, Ordering::Relaxed);
            let held = now_tick().saturating_sub(HOLD_START_TICK.load(Ordering::Relaxed));
            let repeat = if prev_vk == vk { "(自动重复)" } else { "" };
            disarm_timer();
            log::defer_info(format!(
                "[hook] 长按被其它键取消 vk=0x{vk:X}{repeat} held={held}ms state={before:?}"
            ));
        }
        None
    }
}

pub(crate) fn on_key_up(vk: u32) -> Option<Action> {
    if vk != VK_CAPITAL as u32 {
        return None;
    }
    CAPS_UPS.fetch_add(1, Ordering::Relaxed);
    disarm_timer();
    let mut w = WATCHER.lock();
    let before = w.state();
    let action = w.on_caps_up();
    let held = now_tick().saturating_sub(HOLD_START_TICK.load(Ordering::Relaxed));
    HOLD_START_TICK.store(0, Ordering::Relaxed);
    log::defer_info(format!(
        "[hook] CapsLock 松开 state={before:?} -> {action:?} held={held}ms"
    ));
    match action {
        Action::SwitchIme => Some(Action::SwitchIme),
        _ => None,
    }
}

/// 长按阈值定时器到期
pub(crate) fn on_timer_tick() {
    let mut w = WATCHER.lock();
    let before = w.state();
    if w.on_timer() == Action::ToggleCapsLock {
        disarm_timer();
        let held = now_tick().saturating_sub(HOLD_START_TICK.load(Ordering::Relaxed));
        log::defer_info(format!("[hook] 长按触发 state={before:?} held={held}ms"));
        execute(Action::ToggleCapsLock);
    } else {
        // 通常是松开时已 KillTimer,队列里残留的 WM_TIMER
        log::defer_info(format!("[timer] 到期但 state={before:?},忽略"));
    }
}

/// 执行动作:注入合成按键事件
pub(crate) fn execute(action: Action) {
    match action {
        Action::SwitchIme => {
            SWITCH_IME_COUNT.fetch_add(1, Ordering::Relaxed);
            send_win_space();
        }
        Action::ToggleCapsLock => {
            CAPS_TOGGLE_COUNT.fetch_add(1, Ordering::Relaxed);
            if send_caps_toggle() {
                let next = !EXPECT_CAPS_ON.load(Ordering::Relaxed);
                EXPECT_CAPS_ON.store(next, Ordering::Relaxed);
            }
        }
        Action::None => {}
    }
}

// ---------- 按键注入 ----------

pub(crate) fn make_key_input(vk: u16, keyup: bool) -> INPUT {
    unsafe {
        let mut input: INPUT = std::mem::zeroed();
        input.r#type = INPUT_KEYBOARD;
        input.Anonymous.ki = KEYBDINPUT {
            wVk: vk,
            wScan: 0,
            dwFlags: if keyup { KEYEVENTF_KEYUP } else { 0 },
            time: 0,
            dwExtraInfo: 0,
        };
        input
    }
}

/// 注入一组按键并记录失败/耗时。SendInput 在提权前台、安全桌面、
/// 输入队列拥塞时可能失败或阻塞——这正是「按键无效」的另一类原因。
pub(crate) fn send_inputs(label: &str, inputs: &[INPUT]) -> bool {
    let started = now_tick();
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    let elapsed = now_tick().saturating_sub(started);
    let ok = sent as usize == inputs.len();
    if !ok {
        SEND_FAIL_COUNT.fetch_add(1, Ordering::Relaxed);
        let err = unsafe { GetLastError() };
        log::defer_warn(format!(
            "[input] {label} 注入失败 sent={sent}/{} GetLastError={err}(提权前台/安全桌面/输入队列阻塞时会失败)",
            inputs.len()
        ));
    } else if elapsed >= SLOW_HOOK_MS / 2 {
        log::defer_warn(format!(
            "[input] {label} 注入耗时 {elapsed}ms,输入队列可能被阻塞(游戏/全屏/安全桌面)"
        ));
    }
    ok
}

/// 模拟 Win+Space:切换输入法
pub(crate) fn send_win_space() {
    let inputs = [
        make_key_input(VK_LWIN, false),
        make_key_input(VK_SPACE, false),
        make_key_input(VK_SPACE, true),
        make_key_input(VK_LWIN, true),
    ];
    send_inputs("Win+Space", &inputs);
}

/// 合成 CapsLock 按下+释放:切换大小写状态(LED 同步)
pub(crate) fn send_caps_toggle() -> bool {
    let inputs = [
        make_key_input(VK_CAPITAL, false),
        make_key_input(VK_CAPITAL, true),
    ];
    send_inputs("CapsLock", &inputs)
}

// ---------- 定时器 ----------

pub(crate) fn arm_timer() {
    let mut armed = TIMER_ARMED.lock();
    if !*armed {
        let hwnd = TRAY_HWND.load(Ordering::Relaxed) as HWND;
        let ms = *LONG_PRESS_MS.lock();
        // SetTimer 失败时不置位:否则后续按下永远不会重新计时,长按功能静默失效
        if unsafe { SetTimer(hwnd, CAPS_TIMER_ID, ms, None) } == 0 {
            log::defer_warn(format!(
                "[timer] SetTimer 失败(ms={ms},hwnd={hwnd:?}),长按判定本次不可用"
            ));
            return;
        }
        *armed = true;
    }
}

pub(crate) fn disarm_timer() {
    let mut armed = TIMER_ARMED.lock();
    if *armed {
        let hwnd = TRAY_HWND.load(Ordering::Relaxed) as HWND;
        unsafe {
            KillTimer(hwnd, CAPS_TIMER_ID);
        }
        *armed = false;
    }
}
