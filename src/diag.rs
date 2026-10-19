//! 长时间运行问题的诊断:CapsLock 状态漂移/心跳/卡死巡检、崩溃取证。

use crate::*;
use crate::{hook::*, util::*};

/// 单调毫秒时钟
pub(crate) fn now_tick() -> u64 {
    unsafe { GetTickCount64() }
}

/// 记录退出原因(仅首次,用于 [exit] 行)
pub(crate) fn set_exit_reason(reason: &'static str) {
    let mut slot = EXIT_REASON.lock();
    if slot.is_none() {
        *slot = Some(reason);
    }
}


/// 前台窗口所属进程是否提权(UIPI 下提权窗口的键盘输入不会到达本钩子)
pub(crate) fn process_is_elevated(pid: u32) -> bool {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let mut elevated = false;
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) != 0 {
            let mut info: TOKEN_ELEVATION = std::mem::zeroed();
            let mut ret = 0u32;
            if GetTokenInformation(
                token,
                TokenElevation,
                &mut info as *mut TOKEN_ELEVATION as *mut _,
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret,
            ) != 0
            {
                elevated = info.TokenIsElevated != 0;
            }
            CloseHandle(token);
        }
        CloseHandle(process);
        elevated
    }
}

/// 前台窗口、进程 exe 名与提权状态(仅心跳巡检调用,不在钩子内调用)
pub(crate) fn foreground_process_info() -> Option<(String, bool)> {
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
        let name = String::from_utf16_lossy(&buf[..size as usize]);
        let name = std::path::Path::new(&name)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())?;
        Some((name, process_is_elevated(pid)))
    }
}

/// CapsLock 当前开关状态(GetKeyState 低位的 toggle 位;
/// GetAsyncKeyState 的低位是"自上次调用后是否按下",不能用于判断开关)
pub(crate) fn caps_lock_on() -> bool {
    unsafe { GetKeyState(VK_CAPITAL as i32) & 1 != 0 }
}

/// 记录上一会话如何结束(启动时最先写,便于判断上次是否异常消失)
pub(crate) fn log_previous_session(prev: Option<log::PreviousSession>) {
    match prev {
        Some(p) if p.clean() => log::info(&format!("[session] {}", p.summary())),
        Some(p) => log::warn(&format!("[session] {}", p.summary())),
        None => log::info("[session] 无历史日志(首次运行或日志已轮转)"),
    }
}

// ---------- 崩溃取证 ----------

/// 未处理异常过滤器:记录异常码与地址,写 minidump 后交还系统(WER)
pub(crate) unsafe extern "system" fn unhandled_exception_filter(info: *const EXCEPTION_POINTERS) -> i32 {
    let (code, address) = if info.is_null() || (*info).ExceptionRecord.is_null() {
        (0u32, 0usize)
    } else {
        let rec = &*(*info).ExceptionRecord;
        (rec.ExceptionCode as u32, rec.ExceptionAddress as usize)
    };
    log::crash(&format!(
        "未处理异常 code=0x{code:08X} address=0x{address:X}(崩溃转储随后写入 exe 同目录)"
    ));
    match write_crash_dump(info) {
        Some(path) => log::crash(&format!("已写入崩溃转储: {}", path.display())),
        None => log::crash("崩溃转储写入失败"),
    }
    // 0 = EXCEPTION_CONTINUE_SEARCH:继续交给 Windows 错误报告,保留系统事件记录
    0
}

/// 生成 MiniDumpNormal 崩溃转储(覆盖旧文件)
pub(crate) unsafe fn write_crash_dump(info: *const EXCEPTION_POINTERS) -> Option<std::path::PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let path = dir.join("cap-ime-switch.dmp");
    let wide = to_utf16(&path.display().to_string());
    let file = CreateFileW(
        wide.as_ptr(),
        GENERIC_WRITE,
        0,
        std::ptr::null(),
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        std::ptr::null_mut(),
    );
    if file == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut mei: MINIDUMP_EXCEPTION_INFORMATION = std::mem::zeroed();
    mei.ThreadId = GetCurrentThreadId();
    mei.ExceptionPointers = info as *mut EXCEPTION_POINTERS;
    mei.ClientPointers = 0;
    let ok = MiniDumpWriteDump(
        GetCurrentProcess(),
        GetCurrentProcessId(),
        file,
        MiniDumpNormal,
        &mei,
        std::ptr::null(),
        std::ptr::null(),
    );
    CloseHandle(file);
    (ok != 0).then_some(path)
}

// ---------- 看门狗(长时间运行问题取证) ----------

/// 每 30s 巡检一次:落盘钩子事件日志、修复卡死状态、检测 CapsLock 状态漂移、心跳。
pub(crate) fn watchdog_tick() {
    log::flush_deferred();
    let now = now_tick();

    // 1) 状态机卡在 Held:keyup 丢失或 SetTimer 失败,热键将一直无响应
    let state = WATCHER.lock().state();
    if state == State::Held {
        let since = HOLD_START_TICK.load(Ordering::Relaxed);
        let held_ms = now.saturating_sub(since);
        if since != 0 && held_ms >= STUCK_HOLD_MS {
            log::warn(&format!(
                "[watchdog] 状态机在 Held 停留 {held_ms}ms 且长按未触发(可能丢失 keyup/定时器创建失败),强制复位"
            ));
            WATCHER.lock().reset();
            disarm_timer();
            HOLD_START_TICK.store(0, Ordering::Relaxed);
        }
    } else {
        HOLD_START_TICK.store(0, Ordering::Relaxed);
    }

    // 2) 状态与定时器不一致(任一方向都意味着后续热键行为异常)
    let state = WATCHER.lock().state();
    let armed = *TIMER_ARMED.lock();
    if armed != (state == State::Held) {
        log::warn(&format!(
            "[watchdog] 定时器与状态机不一致 state={state:?} armed={armed},已复位"
        ));
        if armed {
            disarm_timer();
        }
        if state == State::Held {
            WATCHER.lock().reset();
        }
    }

    // 3) CapsLock 状态漂移:钩子被系统摘除后原生 CapsLock 会自行翻转,
    //    而本程序没有收到任何事件/没有注入动作——这是「钩子失效」最可靠的间接证据。
    let actual = caps_lock_on();
    let expected = EXPECT_CAPS_ON.load(Ordering::Relaxed);
    if actual != expected {
        if NATIVE_CAPS_PASS.swap(false, Ordering::Relaxed) {
            log::info(&format!(
                "[hook] CapsLock 状态由排除程序的直通事件改变({expected}->{actual}),已同步"
            ));
        } else {
            log::warn(&format!(
                "[hook] CapsLock 状态在未收到本程序事件的情况下变化({expected}->{actual}):钩子可能已被系统摘除,或其它程序改写了状态"
            ));
        }
        EXPECT_CAPS_ON.store(actual, Ordering::Relaxed);
    } else {
        NATIVE_CAPS_PASS.store(false, Ordering::Relaxed);
    }

    // 4) 消息窗口是否还活着(窗口销毁后钩子回调与托盘消息都会失效)
    let hwnd = TRAY_HWND.load(Ordering::Relaxed) as HWND;
    if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
        log::error("[watchdog] 托盘消息窗口已不存在,键盘钩子回调/托盘事件无法继续工作");
    }

    // 5) 心跳
    let last_hb = LAST_HEARTBEAT_TICK.load(Ordering::Relaxed);
    if now.saturating_sub(last_hb) >= HEARTBEAT_MS {
        LAST_HEARTBEAT_TICK.store(now, Ordering::Relaxed);
        log_heartbeat(now);
    }
}

/// 心跳行:最后一次钩子事件的年龄是判断钩子是否还活着的关键。
pub(crate) fn log_heartbeat(now: u64) {
    let state = WATCHER.lock().state();
    let armed = *TIMER_ARMED.lock();
    let last_hook = LAST_HOOK_TICK.load(Ordering::Relaxed);
    let (handles, gdi, user, ws_kb, commit_kb) = process_stats();
    let fg = match foreground_process_info() {
        Some((name, true)) => format!("{name}(提权)"),
        Some((name, false)) => name,
        None => "未知".to_string(),
    };
    log::info(&format!(
        "[hb] uptime={}s hook_calls={} last_hook={}s caps_down={} caps_up={} other_key={} cancelled={} switch_ime={} caps_toggle={} send_fail={} excluded={} slow={} max_hook={}ms state={state:?} armed={armed} caps_on={} expect={} handles={handles} gdi={gdi} user={user} ws={ws_kb}KB commit={commit_kb}KB fg={fg}",
        now.saturating_sub(START_TICK.load(Ordering::Relaxed)) / 1000,
        HOOK_CALLS.load(Ordering::Relaxed),
        now.saturating_sub(last_hook) / 1000,
        CAPS_DOWNS.load(Ordering::Relaxed),
        CAPS_UPS.load(Ordering::Relaxed),
        OTHER_KEY_DOWNS.load(Ordering::Relaxed),
        CANCELLED_COUNT.load(Ordering::Relaxed),
        SWITCH_IME_COUNT.load(Ordering::Relaxed),
        CAPS_TOGGLE_COUNT.load(Ordering::Relaxed),
        SEND_FAIL_COUNT.load(Ordering::Relaxed),
        EXCLUDED_CAPS_COUNT.load(Ordering::Relaxed),
        SLOW_HOOK_COUNT.load(Ordering::Relaxed),
        MAX_HOOK_MS.load(Ordering::Relaxed),
        caps_lock_on(),
        EXPECT_CAPS_ON.load(Ordering::Relaxed),
    ));
}

/// 进程资源快照(句柄/GDI/USER 对象/工作集/提交量),用于发现长时间运行后的泄漏
pub(crate) fn process_stats() -> (u32, u32, u32, usize, usize) {
    unsafe {
        let mut handles = 0u32;
        GetProcessHandleCount(GetCurrentProcess(), &mut handles);
        let gdi = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
        let user = GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS);
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let mut ws_kb = 0usize;
        let mut commit_kb = 0usize;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) != 0 {
            ws_kb = counters.WorkingSetSize / 1024;
            commit_kb = counters.PagefileUsage / 1024;
        }
        (handles, gdi, user, ws_kb, commit_kb)
    }
}

/// 独立后台线程:主线程消息循环被阻塞时,低级键盘钩子回调同样无法执行。
/// 定时器消息也依赖消息循环,因此必须在独立线程里检测。
pub(crate) fn start_watchdog_thread() {
    std::thread::Builder::new()
        .name("diagnostics".to_string())
        .spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_millis(WATCHDOG_THREAD_MS));
            // 主线程卡住时,钩子缓冲日志仍需要有人落盘
            log::flush_deferred();
            if MENU_OPEN.load(Ordering::Relaxed) {
                // 托盘菜单是模态循环,不代表异常
                STALL_WARNED.store(false, Ordering::Relaxed);
                continue;
            }
            let age = now_tick().saturating_sub(LAST_PUMP_TICK.load(Ordering::Relaxed));
            if age >= STALL_WARN_MS {
                if !STALL_WARNED.swap(true, Ordering::Relaxed) {
                    log::warn(&format!(
                        "[watchdog] 主线程已 {}s 未派发消息:低级键盘钩子回调会被系统判定超时并摘除(托盘仍在但按键失效)",
                        age / 1000
                    ));
                }
            } else if age < 30_000 {
                STALL_WARNED.store(false, Ordering::Relaxed);
            }
        })
        .ok();
}
