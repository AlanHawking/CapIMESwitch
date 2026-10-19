//! 开机自启动与提权:Run 键、计划任务、提权/降权重启。

use crate::*;
use crate::{diag::*, reg::*, util::*};

// ---------- 开机自启动 ----------

/// 查询当前 exe 路径(注册表值内容)
pub(crate) fn current_exe_quoted() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!("\"{}\"", exe.display())
}

/// 自启动是否已开启:Run 键下存在且指向当前 exe
pub(crate) fn is_autostart_enabled() -> bool {
    reg_read_value(HKEY_CURRENT_USER, AUTOSTART_KEY, AUTOSTART_VALUE_NAME)
        .as_deref()
        == Some(current_exe_quoted().as_str())
}

/// 切换自启动状态,返回是否成功
pub(crate) fn toggle_autostart() -> bool {
    if is_autostart_enabled() {
        reg_delete_value(HKEY_CURRENT_USER, AUTOSTART_KEY, AUTOSTART_VALUE_NAME)
    } else {
        reg_write_value(
            HKEY_CURRENT_USER,
            AUTOSTART_KEY,
            AUTOSTART_VALUE_NAME,
            &current_exe_quoted(),
        )
    }
}

// ---------- 提权自启动(计划任务) ----------

/// 当前进程是否以管理员权限运行(UIPI 高完整性)
pub(crate) fn is_elevated() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// 当前 exe 绝对路径(不带引号)
pub(crate) fn current_exe_path() -> String {
    std::env::current_exe()
        .unwrap_or_default()
        .display()
        .to_string()
}

/// 同步执行 schtasks 并返回进程退出码是否为 0(隐藏控制台窗口)
pub(crate) fn run_schtasks(args: &str) -> bool {
    unsafe {
        let cmdline = to_utf16(&format!("schtasks.exe {args}"));
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(
            std::ptr::null(),
            cmdline.as_ptr() as *mut u16,
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        ) == 0
        {
            return false;
        }
        CloseHandle(pi.hThread);
        // WAIT_OBJECT_0 = 超时前完成;随后读取退出码判定
        let finished = WaitForSingleObject(pi.hProcess, SCHTASKS_TIMEOUT_MS) == WAIT_OBJECT_0;
        let mut code = 0u32;
        let ok = finished && GetExitCodeProcess(pi.hProcess, &mut code) != 0 && code == 0;
        CloseHandle(pi.hProcess);
        ok
    }
}

/// 开机提权启动计划任务是否已存在
pub(crate) fn scheduled_task_exists() -> bool {
    run_schtasks(&format!("/Query /TN \"{ELEVATED_TASK_NAME}\""))
}

/// 创建开机提权启动计划任务(登录时以最高权限运行;仅提权上下文可成功)
pub(crate) fn create_scheduled_task() -> bool {
    let exe = current_exe_path();
    run_schtasks(&format!(
        "/Create /F /SC ONLOGON /RL HIGHEST /TN \"{ELEVATED_TASK_NAME}\" /TR \"{exe}\""
    ))
}

/// 删除开机提权启动计划任务(仅提权上下文可成功)
pub(crate) fn delete_scheduled_task() -> bool {
    run_schtasks(&format!("/Delete /F /TN \"{ELEVATED_TASK_NAME}\""))
}

/// 提权实例启动时的任务协调:配置要求管理员模式但任务缺失则补建(幂等)。
/// 创建失败返回 false(非致命,调用方提示后继续以管理员运行)。
pub(crate) unsafe fn ensure_scheduled_task() {
    if RUN_AS_ADMIN.load(Ordering::Relaxed) && is_elevated() && !scheduled_task_exists() {
        if create_scheduled_task() {
            log::info(&format!("开机提权启动计划任务已创建: {ELEVATED_TASK_NAME}"));
        } else {
            log::warn("创建开机提权启动计划任务失败");
            show_error(tr().err_create_elevated_task);
        }
    }
}

/// 以管理员权限重启自身(触发 UAC),返回是否成功启动;成功后调用方应立即退出
pub(crate) fn restart_elevated() -> bool {
    unsafe {
        let exe = to_utf16(&current_exe_path());
        let verb = to_utf16("runas");
        let args = to_utf16(RESTART_ARG);
        // 工作目录:exe 所在目录(config.toml 同目录),保证提权实例读到同一配置
        let dir = to_utf16(
            &config_path()
                .and_then(|p| p.parent().map(|d| d.display().to_string()))
                .unwrap_or_default(),
        );
        let ret = ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            exe.as_ptr(),
            args.as_ptr(),
            dir.as_ptr(),
            SW_HIDE,
        );
        let ok = (ret as usize) > 32;
        log::info(&format!("提权重启: ShellExecuteW ret={:?} ok={ok}", ret as usize));
        if ok {
            set_exit_reason("提权重启");
        }
        ok
    }
}

/// 以普通权限重启自身:经任务计划程序中转——由提权实例创建一个
/// 普通权限(/RL LIMITED)的一次性计划任务并立即触发,任务计划程序服务
/// 以当前用户的普通令牌启动 --restart 实例。
/// 不依赖令牌复制/特权启用,规避 UAC 下受限令牌导致
/// CreateProcessWithTokenW(ERROR_ACCESS_DENIED=5) 与
/// CreateProcessAsUserW(ERROR_PRIVILEGE_NOT_HELD=1314) 失败的问题。
pub(crate) fn restart_unelevated() -> bool {
    let exe = current_exe_path();
    // ONCE 触发器的 /ST 仅作格式占位(/Run 无条件立即触发);
    // /RL LIMITED 保证任务以普通权限运行
    let create = format!(
        "/Create /F /SC ONCE /ST 23:59 /RL LIMITED /TN \"{DE_ELEVATE_TASK}\" /TR \"\\\"{exe}\\\" {RESTART_ARG}\""
    );
    if !run_schtasks(&create) {
        log::warn("降权重启失败: 创建一次性降权任务失败");
        return false;
    }
    if !run_schtasks(&format!("/Run /TN \"{DE_ELEVATE_TASK}\"")) {
        log::warn("降权重启失败: 触发一次性降权任务失败");
        run_schtasks(&format!("/Delete /F /TN \"{DE_ELEVATE_TASK}\""));
        return false;
    }
    log::info("降权重启: 一次性降权任务已触发");
    set_exit_reason("降权重启");
    true
}
