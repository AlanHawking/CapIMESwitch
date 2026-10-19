//! CapsLock 重映射工具(系统托盘常驻):
//! - 短按(默认 500ms 内松开)→ 模拟 Win+Space 切换输入法
//! - 长按(≥默认 500ms,选项面板可调)→ 合成 CapsLock 按下/释放,切换大小写
//!
//! 无窗口应用:隐藏消息窗口接收托盘回调,右键托盘图标弹出菜单可退出。
//! 基于 WH_KEYBOARD_LL 全局低级键盘钩子,吞噬原始 CapsLock 事件,
//! 自行判定长短按后注入合成事件。

#![windows_subsystem = "windows"]

mod autostart;
mod caps;
mod config;
mod diag;
mod hook;
mod i18n;
mod icons;
mod log;
mod options;
mod reg;
mod tray;
mod util;

// 子模块通过 `use crate::*` 共享根模块的状态/常量;这里把子模块条目导回根命名空间
use autostart::*;
use diag::*;
use hook::*;
use icons::*;
use options::*;
use reg::*;
use tray::*;
use util::*;
use i18n::Lang;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GENERIC_WRITE, GetLastError, HANDLE,
    HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, POINT, RECT, SIZE, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::Storage::FileSystem::{CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL};
use windows_sys::Win32::Graphics::Gdi::{
    DEFAULT_GUI_FONT, GetDC, GetStockObject, GetTextExtentPoint32W, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT, WHITE_BRUSH, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    DIB_RGB_COLORS, CreateDIBSection, CreateBitmap, DeleteObject, HBRUSH, HBITMAP, HDC,
    CreateSolidBrush, DrawTextW, DT_CENTER, DT_SINGLELINE, DT_VCENTER, InflateRect, RoundRect,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION, MiniDumpNormal, MiniDumpWriteDump,
    SetUnhandledExceptionFilter,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE,
    REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, CreateProcessW, GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess,
    GetCurrentProcessId, GetCurrentThread, GetCurrentThreadId, GetExitCodeProcess,
    GetGuiResources, GetProcessHandleCount, GetThreadPriority, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, WaitForSingleObject, CREATE_NO_WINDOW, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SendInput, TrackMouseEvent, TRACKMOUSEEVENT, TME_LEAVE, INPUT, INPUT_KEYBOARD,
    KEYBDINPUT, KEYEVENTF_KEYUP, VK_CAPITAL, VK_LWIN, VK_SPACE,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Shell::{
    IsUserAnAdmin, Shell_NotifyIconW, ShellExecuteW, NOTIFYICONDATAW, NOTIFYICONDATAW_0, NIF_ICON,
    NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BN_CLICKED, BS_AUTOCHECKBOX, BS_OWNERDRAW, CallNextHookEx,
    GetForegroundWindow, GetWindowThreadProcessId,
    CreateIconFromResource, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, ICONINFO,
    DestroyMenu, DestroyWindow, DispatchMessageW, ES_AUTOHSCROLL, ES_MULTILINE, ES_NUMBER,
    ES_AUTOVSCROLL, ES_READONLY, ES_WANTRETURN, GetCursorPos, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, CBS_DROPDOWNLIST, CBS_HASSTRINGS,
    GetClassLongPtrW, GetClientRect, GetDlgCtrlID, GetDlgItem, GetMessageW,
    GetSystemMetrics, GetParent, GetWindowTextW, GCLP_WNDPROC, GWLP_WNDPROC, IsIconic, IsWindow,
    KillTimer, LoadIconW, LoadImageW, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SendMessageW, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    SetForegroundWindow, SetTimer, SetWindowsHookExW, ShowWindow, SM_CXSCREEN, SM_CYSCREEN,
    IMAGE_ICON, LR_DEFAULTCOLOR,
    SW_HIDE, SW_RESTORE, SW_SHOW, TrackPopupMenu,
    HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    CallWindowProcW, WS_EX_CLIENTEDGE, ICON_BIG,
    ICON_SMALL,
    WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_SETICON,
    TranslateMessage, UnhookWindowsHookEx, ChangeWindowMessageFilterEx, HC_ACTION, HHOOK, HMENU,
    HICON, IDI_APPLICATION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MB_ICONERROR, MB_OK, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MIIM_BITMAP, MENUITEMINFOW, MSG, MSGFLT_ALLOW,
    SetMenuItemInfoW, TPM_RETURNCMD, TPM_RIGHTBUTTON, WH_KEYBOARD_LL, WM_APP,
    WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION, WM_KEYDOWN, WM_KEYUP,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_DRAWITEM, WM_POWERBROADCAST, WM_QUERYENDSESSION,
        WM_NULL, WM_RBUTTONUP, WM_SETFONT, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WS_CAPTION,
    WS_CHILD, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
    WNDCLASSW,
};
use windows_sys::Win32::UI::Controls::{ODS_SELECTED, ODT_BUTTON, DRAWITEMSTRUCT};

/// BM_SETCHECK / BM_GETCHECK 消息(0.59 未导出控件 API,用消息字面量)
const BM_SETCHECK: u32 = 0x00F1;
const BM_GETCHECK: u32 = 0x00F0;
/// WM_MOUSELEAVE 未在 0.59 导出,用消息字面量
const WM_MOUSELEAVE: u32 = 0x02A3;


/// 按钮勾选状态值
const BST_CHECKED: usize = 1;

use caps::{Action, CapsWatcher, State};

/// SetTimer 定时器 id
const CAPS_TIMER_ID: usize = 1;
/// 托盘图标补建重试定时器 id(登录时托盘区域未就绪的竞态兜底)
const TRAY_RETRY_TIMER_ID: usize = 2;
/// 诊断看门狗定时器 id(心脏状态/卡死检测/缓冲日志落盘)
const WATCHDOG_TIMER_ID: usize = 3;
/// 托盘图标补建重试间隔(毫秒)
const TRAY_RETRY_MS: u32 = 2000;
/// 看门狗巡检间隔
const WATCHDOG_INTERVAL_MS: u32 = 30_000;
/// 心跳日志间隔(5 分钟;首条在启动约 30s 后)
const HEARTBEAT_MS: u64 = 5 * 60 * 1000;
/// 首条心跳延迟(启动后 30s)
const FIRST_HEARTBEAT_DELAY_MS: u64 = 30_000;
/// 状态机停留在 Held 超过该时长视为 keyup 丢失(定时器也没到期),强制复位
const STUCK_HOLD_MS: u64 = 10_000;
/// 单个钩子回调超过该时长记 WARN:系统默认 LowLevelHooksTimeout 为 300ms,
/// 超时会被 Windows 静默摘除钩子(托盘仍在但 CapsLock 失效的典型原因)
const SLOW_HOOK_MS: u64 = 100;
/// 主线程超过该时长未派发消息即判定消息循环被阻塞(钩子回调同样无法执行)
const STALL_WARN_MS: u64 = 120_000;
/// 后台看门狗线程巡检间隔
const WATCHDOG_THREAD_MS: u64 = 15_000;
/// 托盘图标 uID
const TRAY_ICON_ID: u32 = 1;
/// 托盘回调消息(WM_APP + 1)
const WM_TRAYICON: u32 = WM_APP + 1;
/// 托盘菜单"退出"命令 ID
const ID_MENU_EXIT: usize = 1001;
/// 托盘菜单"开机启动"命令 ID
const ID_MENU_AUTOSTART: usize = 1002;
/// 托盘菜单"选项"命令 ID
const ID_MENU_OPTIONS: usize = 1003;
/// 托盘菜单"语言"子菜单首个命令 ID(语言项 = 本值 + Lang::all() 索引)
const ID_MENU_LANG_FIRST: usize = 1004;
/// 隐藏窗口类名
const WINDOW_CLASS: &str = "CapIMESwitchTrayWindow";
/// 单实例互斥体名(跨进程唯一)
const SINGLE_INSTANCE_NAME: &str = "CapIMESwitch_SingleInstance";
/// 开机自启动注册表路径(HKCU 下)
const AUTOSTART_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 自启动注册表值名
const AUTOSTART_VALUE_NAME: &str = "CapIMESwitch";
/// 开机提权启动计划任务名(schtasks /TN,卸载时同步清理)
const ELEVATED_TASK_NAME: &str = "CapIMESwitchElevated";
/// 提权/降权重启子实例的启动参数(新实例据此对单实例互斥体做重试)
const RESTART_ARG: &str = "--restart";
/// --restart 实例等待旧实例退出释放互斥体的最长毫秒数
const MUTEX_RETRY_MS: u32 = 15000;
/// schtasks 命令最长等待毫秒数
const SCHTASKS_TIMEOUT_MS: u32 = 30000;
/// 降权重启的一次性中转任务名(提权实例创建并触发,新实例启动时清理)
const DE_ELEVATE_TASK: &str = "CapIMESwitchDeElevateTemp";
/// 选项面板窗口类名
const OPTIONS_WINDOW_CLASS: &str = "CapIMESwitchOptionsWindow";
/// 选项面板控件 ID
const ID_OPT_CHECK_AUTOSTART: usize = 2001;
const ID_OPT_EDIT_DELAY: usize = 2002;
const ID_OPT_SAVE: usize = 2003;
/// 排除程序输入框 ID
const ID_OPT_EDIT_EXCLUDE: usize = 2005;
/// 问号帮助图标 ID(逐行一个)
const ID_OPT_HELP_AUTOSTART: usize = 2008;
const ID_OPT_HELP_DELAY: usize = 2009;
const ID_OPT_HELP_EXCLUDE: usize = 2010;

/// 版本号文本 ID(底部灰色小字)
const ID_OPT_VERSION: usize = 2011;
/// 版权/MIT 许可文本 ID(版本号下方灰色小字)
const ID_OPT_COPYRIGHT: usize = 2016;
/// 说明栏控件 ID(面板底部只读文本,点击/悬浮问号时显示说明)
const ID_OPT_HELP_BAR: usize = 2012;
/// 选项面板语言下拉框 ID
const ID_OPT_COMBO_LANGUAGE: usize = 2013;
/// 以管理员身份启动勾选框 ID
const ID_OPT_CHECK_RUN_AS_ADMIN: usize = 2014;
/// 以管理员身份启动帮助问号 ID
const ID_OPT_HELP_RUN_AS_ADMIN: usize = 2015;
/// 静态控件样式(0.59 未导出 SS_* 常量:SS_CENTER=0x1 水平居中,
/// SS_CENTERIMAGE=0x200 垂直居中,SS_NOTIFY=0x100 可收单击,SS_ICON=0x3 显示图标)
const SS_CENTER: u32 = 0x0001;
const SS_CENTERIMAGE: u32 = 0x0200;
const SS_NOTIFY: u32 = 0x0100;
const SS_ICON: u32 = 0x0003;
/// STM_SETICON 消息(0.59 未导出,用消息字面量)
const STM_SETICON: u32 = 0x0170;
/// 构建期生成的自绘 ICO(多尺寸 16/32/48)
static APP_ICON_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon.ico"));
/// 自绘图标句柄缓存(惰性加载一次,存位模式以保持 static Sync)
static APP_ICON: AtomicUsize = AtomicUsize::new(0);

/// 全局状态机(单线程执行,锁仅作防御)
static WATCHER: Mutex<CapsWatcher> = Mutex::new(CapsWatcher::new());
/// 定时器是否武装中
static TIMER_ARMED: Mutex<bool> = Mutex::new(false);
/// 当前生效的长按判定阈值(毫秒):启动时从 config.toml 加载,保存设置后更新
static LONG_PRESS_MS: Mutex<u32> = Mutex::new(config::DEFAULT_LONG_PRESS_MS);
/// 排除程序列表(小写 exe 文件名):启动时从 config.toml 加载,保存设置后更新
static EXCLUDE_PROCESSES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// 当前界面语言:启动时从 config.toml 解析(默认跟随系统),切换后即时更新
static LANGUAGE: Mutex<Lang> = Mutex::new(Lang::Zh);
/// 以管理员身份开机自启:启动时从 config.toml 加载,保存设置后更新
static RUN_AS_ADMIN: AtomicBool = AtomicBool::new(false);
/// 真实窗口测试串行门:两个测试共享进程级窗口状态(OPTIONS_OPEN/OPTIONS_HWND),
/// 并行运行会互相污染,测试内必须持锁
#[cfg(test)]
static TEST_WINDOW_LOCK: Mutex<()> = Mutex::new(());
/// 选项面板是否打开(打开期间屏蔽托盘交互)
static OPTIONS_OPEN: AtomicBool = AtomicBool::new(false);
/// 选项面板窗口句柄(面板已打开时托盘点击置前用),存位模式以保持 static Sync
static OPTIONS_HWND: AtomicUsize = AtomicUsize::new(0);
/// 当前点击固定的问号控件 ID(说明栏保持显示);None 表示未固定
static HELP_PINNED: Mutex<Option<usize>> = Mutex::new(None);
/// Static 类原始窗口过程(问号图标的子类化链回目标)
static ORIG_STATIC_PROC: AtomicUsize = AtomicUsize::new(0);
/// 当前语言的全部用户可见字符串(锁在返回后立即释放,引用为 'static)
fn tr() -> &'static i18n::Strings {
    LANGUAGE.lock().strings()
}

/// 用参数按序替换模板中的 `{}`(模板来自 i18n 表,属运行期值,不能直接用 format!)
fn tpl(template: &str, args: &[&dyn std::fmt::Display]) -> String {
    let mut out = template.to_string();
    for a in args {
        out = out.replacen("{}", &a.to_string(), 1);
    }
    out
}

/// 隐藏窗口句柄(托盘回调路由),存位模式以保持 static Sync
static TRAY_HWND: AtomicUsize = AtomicUsize::new(0);
/// TaskbarCreated 动态消息号(资源管理器重启后重建图标)
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

// ---------- 诊断计数器(长时间运行问题取证) ----------

/// 钩子回调次数(不区分按键)
static HOOK_CALLS: AtomicU64 = AtomicU64::new(0);
static CAPS_DOWNS: AtomicU64 = AtomicU64::new(0);
static CAPS_UPS: AtomicU64 = AtomicU64::new(0);
/// 按住期间的其它键按下次数(含键盘自动重复,会取消本次长按判定)
static OTHER_KEY_DOWNS: AtomicU64 = AtomicU64::new(0);
/// 因其它键而取消的 CapsLock 手势数
static CANCELLED_COUNT: AtomicU64 = AtomicU64::new(0);
static SWITCH_IME_COUNT: AtomicU64 = AtomicU64::new(0);
static CAPS_TOGGLE_COUNT: AtomicU64 = AtomicU64::new(0);
/// SendInput 失败次数(UIPI/安全桌面等)
static SEND_FAIL_COUNT: AtomicU64 = AtomicU64::new(0);
/// 命中排除列表而直通的 CapsLock 事件数
static EXCLUDED_CAPS_COUNT: AtomicU64 = AtomicU64::new(0);
/// 钩子回调耗时超过 SLOW_HOOK_MS 的次数
static SLOW_HOOK_COUNT: AtomicU64 = AtomicU64::new(0);
/// 观测到的单次钩子回调最大耗时(毫秒)
static MAX_HOOK_MS: AtomicU64 = AtomicU64::new(0);
/// 最近一次收到非注入键盘事件的时刻(GetTickCount64)
static LAST_HOOK_TICK: AtomicU64 = AtomicU64::new(0);
/// 进程启动时刻(计算运行时长;GetTickCount64 是系统开机时长,不能直接用)
static START_TICK: AtomicU64 = AtomicU64::new(0);
/// 主线程最近一次派发消息的时刻
static LAST_PUMP_TICK: AtomicU64 = AtomicU64::new(0);
/// 最近一次心跳日志时刻
static LAST_HEARTBEAT_TICK: AtomicU64 = AtomicU64::new(0);
/// 本次 CapsLock 按下进入 Held 的时刻
static HOLD_START_TICK: AtomicU64 = AtomicU64::new(0);
/// 本程序认知的 CapsLock 开关状态(合成事件/直通事件后维护)
static EXPECT_CAPS_ON: AtomicBool = AtomicBool::new(false);
/// 自上次巡检以来是否有 CapsLock 直通(排除程序)事件
static NATIVE_CAPS_PASS: AtomicBool = AtomicBool::new(false);
/// 托盘菜单弹出中(避免把模态菜单误判为主线程阻塞)
static MENU_OPEN: AtomicBool = AtomicBool::new(false);
/// 消息循环阻塞是否已告警(每次阻塞只告警一次)
static STALL_WARNED: AtomicBool = AtomicBool::new(false);
/// 排除列表存在但读不到前景进程时的告警节流时刻
static LAST_EXCL_WARN_TICK: AtomicU64 = AtomicU64::new(0);
/// 退出原因(写入正常退出标记)
static EXIT_REASON: Mutex<Option<&'static str>> = Mutex::new(None);

fn main() {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_default();
    let log_file = log::init(&exe_dir);
    // 上一会话摘要必须在写启动行之前读取(只看 [hb]/[exit] 标记,顺序并非强制)
    let previous = log::previous_session();

    // panic 会先经过 hook 再 abort(extern "system" 回调不允许 unwind),
    // 因此这里必须把 panic 信息落盘,否则托盘程序会"静默消失"
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        log::crash(&format!("panic at {location}: {info}"));
        log::flush_deferred();
    }));

    unsafe {
        // 未处理异常(访问违例等)先记录再写 minidump,最后交还系统
        SetUnhandledExceptionFilter(Some(unhandled_exception_filter));
        // 声明 Per-Monitor V2 DPI 感知。进程默认 DPI-unaware,托盘图标会被 26H1 走
        // 系统 DPI 虚拟化/位图拉伸路径合成(表现为红底+模糊、悬停重绘恢复);
        // PMv2 后 shell 用当前 DPI 高清路径渲染。必须在任何窗口创建前调用。
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    log::info(&format!(
        "CapIMESwitch v{} 启动 pid={} tid={} exe={:?} 管理员={}",
        env!("CARGO_PKG_VERSION"),
        unsafe { GetCurrentProcessId() },
        unsafe { GetCurrentThreadId() },
        std::env::current_exe().unwrap_or_default(),
        is_elevated()
    ));
    log::info(&format!("日志文件: {}(超过 2MB 轮转为 .1)", log_file.display()));

    // 尽早加载持久化设置(缺失或损坏时保持默认值),让后续错误提示使用正确语言
    if let Some(path) = config_path() {
        let cfg = config::load(&path);
        let lang = resolve_language(&cfg.language);
        log::info(&format!(
            "配置: 文件={} 存在={} 延迟={}ms 排除={:?} 语言={}({}) 管理员模式={}",
            path.display(),
            path.exists(),
            cfg.long_press_ms,
            cfg.exclude_processes,
            cfg.language,
            lang.code(),
            cfg.run_as_admin
        ));
        *LONG_PRESS_MS.lock() = cfg.long_press_ms;
        *EXCLUDE_PROCESSES.lock() = cfg.exclude_processes;
        *LANGUAGE.lock() = lang;
        RUN_AS_ADMIN.store(cfg.run_as_admin, Ordering::Relaxed);
    }

    // 环境快照:系统版本、提权状态、DPI、钩子超时策略、CapsLock 初始状态。
    // LowLevelHooksTimeout 是低级钩子回调的硬超时(默认 300ms),超时会被系统静默摘钩。
    let build = reg_read_value(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuildNumber",
    )
    .unwrap_or_else(|| "?".to_string());
    let product = reg_read_value(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "ProductName",
    )
    .unwrap_or_else(|| "Windows".to_string());
    let hook_timeout = reg_read_dword(
        HKEY_CURRENT_USER,
        r"Control Panel\Desktop",
        "LowLevelHooksTimeout",
    )
    .map(|v| format!("{v}ms"))
    .unwrap_or_else(|| "缺省(默认 300ms)".to_string());
    let caps_on = caps_lock_on();
    EXPECT_CAPS_ON.store(caps_on, Ordering::Relaxed);
    log::info(&format!(
        "环境: {product} build={build} dpi={} 线程优先级={} CapsLock={} LowLevelHooksTimeout={hook_timeout} 参数={:?}",
        unsafe { GetDpiForSystem() },
        unsafe { GetThreadPriority(GetCurrentThread()) },
        if caps_on { "开" } else { "关" },
        std::env::args().collect::<Vec<_>>()
    ));
    let now = now_tick();
    START_TICK.store(now, Ordering::Relaxed);
    LAST_PUMP_TICK.store(now, Ordering::Relaxed);
    LAST_HOOK_TICK.store(now, Ordering::Relaxed);
    LAST_HEARTBEAT_TICK.store(
        now.saturating_sub(HEARTBEAT_MS - FIRST_HEARTBEAT_DELAY_MS),
        Ordering::Relaxed,
    );

    unsafe {
        // 单实例:命名互斥体跨进程唯一(类名仅进程内有效,不能用于跨进程检测)。
        // --restart(提权/降权重启子实例)轮询等待旧实例退出释放互斥体后再进入。
        let restarting = std::env::args().any(|a| a == RESTART_ARG);
        // 降权重启的子实例(非提权):清理提权实例创建的一次性中转计划任务
        if restarting && !is_elevated() {
            run_schtasks(&format!("/Delete /F /TN \"{DE_ELEVATE_TASK}\""));
        }
        let mutex_name = to_utf16(SINGLE_INSTANCE_NAME);
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(MUTEX_RETRY_MS as u64);
        let _instance_mutex = loop {
            let m = CreateMutexW(std::ptr::null_mut(), 0, mutex_name.as_ptr());
            if m.is_null() {
                let err = GetLastError();
                log::error(&format!("创建实例锁失败 GetLastError={err}"));
                show_error(tr().err_instance_lock);
                return;
            }
            if GetLastError() != ERROR_ALREADY_EXISTS {
                break m;
            }
            // 已有实例:非重启场景直接退出;重启场景轮询等待旧实例释放
            CloseHandle(m);
            if !restarting {
                log::warn("检测到已有实例,退出");
                show_error(tr().err_already_running);
                return;
            }
            if std::time::Instant::now() >= deadline {
                log::warn("重启等待旧实例退出超时");
                show_error(tr().err_already_running);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        };
        // 句柄保持存活至进程退出(进程结束自动释放,无需 CloseHandle)
        // 上一会话摘要只在成为主实例后写:二次启动会共用同一日志,不能把正在运行的实例判成异常退出
        log_previous_session(previous);

        let hmod = GetModuleHandleW(std::ptr::null::<u16>());

        if !register_window_class(hmod) {
            let err = GetLastError();
            log::error(&format!("注册主窗口类失败 GetLastError={err}"));
            show_error(&tpl(tr().err_register_class, &[&err]));
            return;
        }
        log::info("主窗口类注册成功");
        if !register_options_window_class(hmod) {
            let err = GetLastError();
            log::error(&format!("注册选项面板窗口类失败 GetLastError={err}"));
            show_error(&tpl(tr().err_register_options_class, &[&err]));
            return;
        }
        log::info("选项面板窗口类注册成功");

        let hwnd = create_hidden_window(hmod);
        if hwnd.is_null() {
            let err = GetLastError();
            log::error(&format!("创建托盘窗口失败 GetLastError={err}"));
            show_error(tr().err_create_tray_window);
            return;
        }
        TRAY_HWND.store(hwnd as usize, Ordering::Relaxed);
        log::info(&format!("托盘窗口创建成功 hwnd={hwnd:?}"));

        // 监听资源管理器重启(托盘图标丢失时自动重建)。
        // 窗口是普通顶层窗口(不可见),才能收到 TaskbarCreated 广播与关机/休眠消息;
        // 提权实例还需放行 shell(中完整性)发来的注册消息,否则会被 UIPI 挡掉。
        let class_name = to_utf16("TaskbarCreated");
        let taskbar_msg = RegisterWindowMessageW(class_name.as_ptr());
        TASKBAR_CREATED_MSG.store(taskbar_msg, Ordering::Relaxed);
        if taskbar_msg != 0
            && ChangeWindowMessageFilterEx(hwnd, taskbar_msg, MSGFLT_ALLOW, std::ptr::null_mut()) == 0
        {
            log::warn(&format!(
                "TaskbarCreated 消息过滤器设置失败 GetLastError={},资源管理器重启后托盘图标可能无法重建",
                GetLastError()
            ));
        }

        // 登录/开机阶段 Explorer 通知区域可能尚未就绪,Shell_NotifyIconW 会返回
        // E_FAIL(0x80004005)。托盘图标失败不致命——键盘钩子不依赖托盘,照常安装;
        // 启动补建重试定时器,托盘就绪后自动添加,避免提权登录时程序直接退出。
        if !add_tray_icon(hwnd) {
            let err = GetLastError();
            log::warn(&format!("添加托盘图标失败 GetLastError={err},启动补建重试"));
            SetTimer(hwnd, TRAY_RETRY_TIMER_ID, TRAY_RETRY_MS, None);
        } else {
            log::info("托盘图标添加成功");
        }

        let hook: HHOOK = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), hmod, 0);
        if hook.is_null() {
            let err = GetLastError();
            log::error(&format!("安装键盘钩子失败 GetLastError={err}"));
            show_error(&tpl(tr().err_install_hook, &[&err]));
            return;
        }
        log::info(&format!("键盘钩子安装成功 hook={hook:?},进入消息循环"));

        // 提权模式:确保开机提权启动计划任务存在(创建仅提权上下文可成功,
        // 失败非致命——本会话仍以管理员运行,仅影响下次开机)
        ensure_scheduled_task();

        // 看门狗:周期性心跳、卡死检测、钩子事件日志落盘
        if SetTimer(hwnd, WATCHDOG_TIMER_ID, WATCHDOG_INTERVAL_MS, None) == 0 {
            log::error(&format!(
                "创建诊断看门狗定时器失败 GetLastError={},心跳/卡死检测不可用",
                GetLastError()
            ));
        }
        start_watchdog_thread();

        // 消息泵:派发托盘回调、WM_TIMER 与 WM_DESTROY 给窗口过程
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let ret = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if ret == -1 {
                let err = GetLastError();
                set_exit_reason("消息循环错误");
                log::error(&format!("GetMessageW 失败 GetLastError={err},退出消息循环"));
                break;
            }
            if ret == 0 {
                break; // WM_QUIT
            }
            LAST_PUMP_TICK.store(now_tick(), Ordering::Relaxed);
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let reason = (*EXIT_REASON.lock()).unwrap_or("WM_QUIT");
        log::info(&format!(
            "[exit] clean reason={reason} uptime={}s",
            now_tick().saturating_sub(START_TICK.load(Ordering::Relaxed)) / 1000
        ));
        log::flush_deferred();
        KillTimer(hwnd, CAPS_TIMER_ID);
        KillTimer(hwnd, TRAY_RETRY_TIMER_ID);
        KillTimer(hwnd, WATCHDOG_TIMER_ID);
        remove_tray_icon(hwnd);
        destroy_menu_icon_bitmaps();
        destroy_panel_icons();
        UnhookWindowsHookEx(hook);
        if let Some(icon) = load_app_icon() {
            DestroyIcon(icon);
            APP_ICON.store(0, Ordering::Relaxed);
        }
    }
}

// ---------- 窗口与托盘 ----------

/// 注册隐藏窗口类(托盘回调需要接收消息的窗口)
unsafe fn register_window_class(hmod: *mut core::ffi::c_void) -> bool {
    let class_name = to_utf16(WINDOW_CLASS);
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hmod,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    RegisterClassW(&wc) != 0
}

/// 创建隐藏顶层窗口(不显示、不在任务栏)。
///
/// 必须是普通顶层窗口而不是 message-only 窗口:message-only 窗口不接收广播消息,
/// 收不到 `TaskbarCreated`(资源管理器重启)、`WM_QUERYENDSESSION`/`WM_ENDSESSION`
/// (关机/注销)与 `WM_POWERBROADCAST`(休眠/唤醒),这些正是长时间运行后异常的
/// 常见触发点。窗口 style=0 且从未 ShowWindow,不会出现在任务栏/Alt+Tab。
unsafe fn create_hidden_window(hmod: *mut core::ffi::c_void) -> HWND {
    let class_name = to_utf16(WINDOW_CLASS);
    let title = to_utf16("CapIMESwitch");
    CreateWindowExW(
        0,
        class_name.as_ptr(),
        title.as_ptr(),
        0,
        0,
        0,
        0,
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hmod,
        std::ptr::null_mut(),
    )
}

/// 窗口过程:处理托盘回调、菜单命令、定时器
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAYICON => {
            let evt = (lparam as usize) & 0xffff;
            match evt as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU | WM_LBUTTONUP => {
                    // 选项面板打开期间不弹菜单(避免面板与菜单状态不同步),改而把面板置前,
                    // 防止被其他窗口覆盖、误以为托盘点击无效
                    if OPTIONS_OPEN.load(Ordering::Relaxed) {
                        bring_options_to_front();
                    } else {
                        show_tray_menu(hwnd);
                    }
                }
                _ => {}
            }
            0
        }
        WM_TIMER => {
            if wparam == CAPS_TIMER_ID as _ {
                on_timer_tick();
            } else if wparam == TRAY_RETRY_TIMER_ID as _ {
                // 登录竞态补建:托盘就绪后添加成功即停止重试
                if add_tray_icon(hwnd) {
                    KillTimer(hwnd, TRAY_RETRY_TIMER_ID);
                    log::info("托盘图标补建成功(重试)");
                }
            } else if wparam == WATCHDOG_TIMER_ID as _ {
                watchdog_tick();
            }
            0
        }
        WM_QUERYENDSESSION => {
            // 关机/注销/重启(含 Windows 更新自动重启):进程随后会被系统结束,
            // 若日志在这里中断,启动侧会把上一会话判为「未记录正常退出」
            log::warn(&format!(
                "[power] WM_QUERYENDSESSION: 系统准备关机/注销/重启 lparam=0x{:X}",
                lparam
            ));
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ENDSESSION => {
            let ending = wparam != 0;
            log::warn(&format!(
                "[power] WM_ENDSESSION wparam={wparam}: {}",
                if ending {
                    "会话确实结束(关机/注销/重启),进程随后被系统终止"
                } else {
                    "关机被取消,进程继续运行"
                }
            ));
            if ending {
                // 先落盘钩子缓冲,再写退出标记,避免标记被后续日志行覆盖
                log::flush_deferred();
                log::info("[exit] clean reason=系统会话结束(关机/注销/重启)");
            } else {
                log::flush_deferred();
            }
            0
        }
        WM_POWERBROADCAST => {
            let evt = wparam as u32;
            match evt {
                0x0004 => log::warn("[power] 系统即将休眠(PBT_APMSUSPEND)"),
                0x0007 | 0x0012 => {
                    // 睡眠可能发生在按住 CapsLock 期间:timer 与状态机可能停在 Held,
                    // 唤醒后先复位,避免钩子线程恢复后热键第一次无响应
                    WATCHER.lock().reset();
                    disarm_timer();
                    HOLD_START_TICK.store(0, Ordering::Relaxed);
                    LAST_PUMP_TICK.store(now_tick(), Ordering::Relaxed);
                    let actual = caps_lock_on();
                    EXPECT_CAPS_ON.store(actual, Ordering::Relaxed);
                    log::warn(&format!(
                        "[power] 系统已唤醒(0x{evt:04X}),状态机已复位,CapsLock 实际={actual}"
                    ));
                }
                _ => {}
            }
            1 // TRUE
        }
        WM_CLOSE => {
            log::warn("[ui] 收到 WM_CLOSE");
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            set_exit_reason("托盘窗口销毁");
            PostQuitMessage(0);
            0
        }
        m if m == TASKBAR_CREATED_MSG.load(Ordering::Relaxed) => {
            // Explorer 重启(TaskbarCreated):重建托盘图标;若重试定时器仍在跑,成功即停止
            if add_tray_icon(hwnd) {
                KillTimer(hwnd, TRAY_RETRY_TIMER_ID);
                log::info("[tray] 资源管理器重启,托盘图标已重建");
            } else {
                log::warn(&format!(
                    "[tray] 资源管理器重启后重建托盘图标失败 GetLastError={},启动重试",
                    GetLastError()
                ));
                SetTimer(hwnd, TRAY_RETRY_TIMER_ID, TRAY_RETRY_MS, None);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------- 语言(i18n) ----------

/// 解析配置中的语言值:支持的语言直接使用;auto 与未知值按系统 UI 语言解析
fn resolve_language(cfg_lang: &str) -> Lang {
    match Lang::parse(cfg_lang) {
        Some(l) => l,
        None => system_language(),
    }
}

/// 系统 UI 语言:按 LCID 主语言映射到支持的语言,未知回退中文
fn system_language() -> Lang {
    lang_from_lcid(unsafe { GetUserDefaultUILanguage() })
}

/// 按 LCID 主语言(低 10 位)映射语言,未知语言回退中文
fn lang_from_lcid(lcid: u16) -> Lang {
    match lcid & 0x3FF {
        0x04 => Lang::Zh, // 中文系(zh-CN/HK/TW/SG/MO)
        0x09 => Lang::En, // 英文系(en-US/GB/CA/AU/NZ)
        0x11 => Lang::Ja, // 日本语(ja-JP)
        0x12 => Lang::Ko, // 韩语系(ko-KR)
        0x0C => Lang::Fr, // 法语系(fr-FR/CA/BE/CH)
        0x07 => Lang::De, // 德语系(de-DE/CH/AT/LU)
        0x0A => Lang::Es, // 西班牙语系(es-ES/MX...)
        0x19 => Lang::Ru, // 俄语系(ru-RU)
        _ => Lang::Zh,    // 未知语言回退中文
    }
}

/// 切换运行语言:更新全局状态、托盘 tooltip,并持久化到 config.toml(language 字段)
fn set_language(lang: Lang) {
    {
        let mut cur = LANGUAGE.lock();
        if *cur == lang {
            return;
        }
        *cur = lang;
    }
    log::info(&format!("切换语言: {}", lang.code()));
    unsafe { update_tray_tooltip() };
    if let Some(path) = config_path() {
        let mut cfg = config::load(&path);
        cfg.language = lang.code().to_string();
        if !config::save(&cfg, &path) {
            log::warn("保存语言设置失败");
        }
    }
}

#[cfg(test)]
mod lang_tests {
    use super::*;

    #[test]
    fn lcid_maps_chinese_variants_to_zh() {
        // zh-CN / zh-TW / zh-HK / zh-SG / zh-MO 主语言均为 0x04
        for lcid in [0x0804u16, 0x0404, 0x0C04, 0x1004, 0x1404] {
            assert_eq!(lang_from_lcid(lcid), Lang::Zh, "lcid=0x{lcid:04X}");
        }
    }

    #[test]
    fn lcid_maps_english_variants_to_en() {
        // en-US / en-GB / en-CA / en-AU / en-NZ 主语言均为 0x09
        for lcid in [0x0409u16, 0x0809, 0x1009, 0x0C09, 0x1409] {
            assert_eq!(lang_from_lcid(lcid), Lang::En, "lcid=0x{lcid:04X}");
        }
    }

    #[test]
    fn lcid_maps_ja_ko_ru_variants() {
        assert_eq!(lang_from_lcid(0x0411), Lang::Ja); // ja-JP
        assert_eq!(lang_from_lcid(0x0412), Lang::Ko); // ko-KR
        assert_eq!(lang_from_lcid(0x0419), Lang::Ru); // ru-RU
    }

    #[test]
    fn lcid_maps_fr_de_es_variants() {
        for lcid in [0x040Cu16, 0x080C, 0x0C0C, 0x140C] {
            assert_eq!(lang_from_lcid(lcid), Lang::Fr, "lcid=0x{lcid:04X}"); // fr-FR/BE/CA/CH
        }
        for lcid in [0x0407u16, 0x0807, 0x0C07, 0x1007] {
            assert_eq!(lang_from_lcid(lcid), Lang::De, "lcid=0x{lcid:04X}"); // de-DE/CH/AT/LU
        }
        for lcid in [0x040Au16, 0x080A, 0x0C0A] {
            assert_eq!(lang_from_lcid(lcid), Lang::Es, "lcid=0x{lcid:04X}"); // es-ES/MX/...
        }
    }

    #[test]
    fn unknown_lcid_falls_back_to_zh() {
        // 意大利语/葡萄牙语/南非荷兰语等未支持语言回退中文
        assert_eq!(lang_from_lcid(0x0410), Lang::Zh); // it-IT
        assert_eq!(lang_from_lcid(0x0816), Lang::Zh); // pt-PT
        assert_eq!(lang_from_lcid(0x0436), Lang::Zh); // af-ZA
    }
}

#[cfg(test)]
mod tray_raise_tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GW_HWNDPREV, GetWindow, PM_REMOVE, PeekMessageW, SW_MINIMIZE,
        WS_OVERLAPPEDWINDOW,
    };

    /// a 是否在 b 的 z 序上方(从 b 向上走链找 a)
    fn is_above(a: HWND, b: HWND) -> bool {
        let mut cur = unsafe { GetWindow(b, GW_HWNDPREV) };
        while !cur.is_null() {
            if cur == a {
                return true;
            }
            cur = unsafe { GetWindow(cur, GW_HWNDPREV) };
        }
        false
    }

    fn pump(ms: u64) {
        let start = Instant::now();
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while (start.elapsed().as_millis() as u64) < ms {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn find_menu() -> HWND {
        unsafe { FindWindowW(to_utf16("#32768").as_ptr(), std::ptr::null()) }
    }

    #[test]
    fn tray_click_raises_open_options_panel() {
        let _gate = TEST_WINDOW_LOCK.lock();
        unsafe {
            let hmod = GetModuleHandleW(std::ptr::null::<u16>());
            // 与 panel_layout_tests 并行运行时窗口类可能已被对方注册(类注册后进程内不注销)
            let class_ok =
                register_window_class(hmod) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
            assert!(class_ok, "注册托盘窗口类");
            let opt_class_ok =
                register_options_window_class(hmod) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
            assert!(opt_class_ok, "注册面板窗口类");

            let tray = create_hidden_window(hmod);
            assert!(!tray.is_null(), "创建隐藏窗口");

            // 打开选项面板(真实窗口)
            open_options_panel(tray);
            let opt = FindWindowW(to_utf16(OPTIONS_WINDOW_CLASS).as_ptr(), std::ptr::null());
            assert!(!opt.is_null(), "选项面板应已创建");
            assert!(OPTIONS_OPEN.load(Ordering::Relaxed));
            assert_eq!(OPTIONS_HWND.load(Ordering::Relaxed) as HWND, opt, "句柄已记录");
            pump(100);

            // 覆盖窗口(同一类,普通顶层窗口)
            let cover = CreateWindowExW(
                0,
                to_utf16(WINDOW_CLASS).as_ptr(),
                to_utf16("cover-probe").as_ptr(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                400,
                300,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hmod,
                std::ptr::null_mut(),
            );
            assert!(!cover.is_null(), "创建覆盖窗口");
            ShowWindow(cover, SW_SHOW);
            pump(100);
            // topmost 闪烁强制覆盖窗口置顶(不依赖前台权限,确定性)
            SetWindowPos(cover, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            SetWindowPos(cover, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            pump(100);
            assert!(is_above(cover, opt), "覆盖窗口应在面板之上");

            // 托盘点击 → 面板置前,且不弹菜单
            assert!(find_menu().is_null(), "点击前不应有菜单");
            wnd_proc(tray, WM_TRAYICON, 0, WM_RBUTTONUP as LPARAM);
            pump(300);
            // 用户可见效果:面板回到覆盖窗口之上
            assert!(is_above(opt, cover), "面板应被置前(覆盖窗口之上)");
            assert!(find_menu().is_null(), "面板打开期间不应弹菜单");

            // 最小化面板 → 托盘点击 → 还原并置前
            ShowWindow(opt, SW_MINIMIZE);
            pump(100);
            assert_ne!(IsIconic(opt), 0, "面板已最小化");
            wnd_proc(tray, WM_TRAYICON, 0, WM_RBUTTONUP as LPARAM);
            pump(300);
            assert_eq!(IsIconic(opt), 0, "面板应被还原");
            assert!(is_above(opt, cover), "还原后面板应在覆盖窗口之上");

            // 关闭面板 → 状态清理
            PostMessageW(opt, WM_CLOSE, 0, 0);
            pump(200);
            assert_eq!(IsWindow(opt), 0, "面板应已销毁");
            assert!(!OPTIONS_OPEN.load(Ordering::Relaxed));
            assert_eq!(OPTIONS_HWND.load(Ordering::Relaxed), 0, "句柄应已清空");

            DestroyWindow(cover);
            DestroyWindow(tray);
        }
    }
}
