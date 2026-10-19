//! CapsLock 重映射工具(系统托盘常驻):
//! - 短按(默认 500ms 内松开)→ 模拟 Win+Space 切换输入法
//! - 长按(≥默认 500ms,选项面板可调)→ 合成 CapsLock 按下/释放,切换大小写
//!
//! 无窗口应用:隐藏消息窗口接收托盘回调,右键托盘图标弹出菜单可退出。
//! 基于 WH_KEYBOARD_LL 全局低级键盘钩子,吞噬原始 CapsLock 事件,
//! 自行判定长短按后注入合成事件。

#![windows_subsystem = "windows"]

mod caps;
mod config;
mod i18n;
mod log;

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

/// 单调毫秒时钟
fn now_tick() -> u64 {
    unsafe { GetTickCount64() }
}

/// 记录退出原因(仅首次,用于 [exit] 行)
fn set_exit_reason(reason: &'static str) {
    let mut slot = EXIT_REASON.lock();
    if slot.is_none() {
        *slot = Some(reason);
    }
}


/// 从 ICO 中挑选与目标尺寸最接近的原生图像条目,使其能被"原样"给定或最小缩放。
/// 保证托盘/窗口在当前 DPI 下命中精确像素尺寸,避免 shell 缩放引入模糊与色偏。
fn ico_for_size(data: &[u8], target: u32) -> Option<(*const u8, u32)> {
    if data.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    let mut best: Option<(u32, usize, u32)> = None; // (距离, offset, length)
    for i in 0..count {
        let entry = 6 + i * 16;
        if entry + 16 > data.len() {
            break;
        }
        let width = data[entry] as usize;
        let height = data[entry + 1] as usize;
        let size = if width == 0 { 256 } else { width.max(height) as u32 };
        let len = u32::from_le_bytes([
            data[entry + 8],
            data[entry + 9],
            data[entry + 10],
            data[entry + 11],
        ]) as usize;
        let off = u32::from_le_bytes([
            data[entry + 12],
            data[entry + 13],
            data[entry + 14],
            data[entry + 15],
        ]) as usize;
        if off + len <= data.len() {
            let dist = size.abs_diff(target);
            if best.is_none_or(|(d, _, _)| dist < d) {
                best = Some((dist, off, len as u32));
            }
        }
    }
    best.map(|(_, off, len)| unsafe { (data.as_ptr().add(off), len) })
}

/// 从嵌入资源加载应用图标(仅加载一次,失败返回 None 由调用方兜底)。
/// 按系统 DPI 计算托盘目标像素(16px@100%; 125%→20px; 150%→24px),优先从 exe 资源
/// `LoadImageW` 加载(与多数第三方应用一致,便于 26H1 浮出层正确处理),失败回退内存解析。
fn load_app_icon() -> Option<HICON> {
    let cached = APP_ICON.load(Ordering::Relaxed);
    if cached != 0 {
        return Some(cached as HICON);
    }
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let target = ((16u32 * dpi + 48) / 96).min(256);
    let icon = match icon_from_resource(target) {
        Some(h) => {
            log::info(&format!("托盘图标:从 exe 资源加载 {target}px"));
            Some(h)
        }
        None => {
            let err = unsafe { GetLastError() };
            log::warn(&format!("托盘图标:资源加载失败(GetLastError={err}),回退内存解析 {target}px"));
            ico_for_size(APP_ICON_BYTES, target).and_then(|(ptr, len)| unsafe {
                let icon = CreateIconFromResource(ptr, len, 1, 0x00030000);
                (!icon.is_null()).then_some(icon)
            })
        }
    };
    if let Some(h) = icon {
        APP_ICON.store(h as usize, Ordering::Relaxed);
    }
    icon
}

/// 从 exe 资源加载应用图标。build.rs 的 winres 将自定义图标以资源 name=1 嵌入,
/// 这里按目标尺寸取最匹配的原生分辨率,尽可能免于系统缩放。
fn icon_from_resource(target: u32) -> Option<HICON> {
    let hmod = unsafe { GetModuleHandleW(std::ptr::null::<u16>()) };
    if hmod.is_null() {
        return None;
    }
    let raw = unsafe {
        LoadImageW(
            hmod,
            1 as *const u16,
            IMAGE_ICON,
            target as i32,
            target as i32,
            LR_DEFAULTCOLOR,
        )
    };
    let icon = raw as HICON;
    (!icon.is_null()).then_some(icon)
}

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
    log_previous_session(previous);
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

/// 添加系统托盘图标
unsafe fn add_tray_icon(hwnd: HWND) -> bool {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = load_app_icon().unwrap_or_else(|| unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) });
    set_utf16(&mut nid.szTip, tr().tray_tooltip);
    let ok = Shell_NotifyIconW(NIM_ADD, &nid) != 0;
    if ok {
        nid.Anonymous = NOTIFYICONDATAW_0 {
            uVersion: NOTIFYICON_VERSION_4,
        };
        Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
    ok
}

/// 移除系统托盘图标(退出前)
unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

/// 托盘右键菜单:开机启动(带勾选标记)+ 选项 + 语言子菜单 + 退出
unsafe fn show_tray_menu(hwnd: HWND) {
    SetForegroundWindow(hwnd);
    let menu = CreatePopupMenu();
    let strings = tr();

    // 开机启动:根据注册表当前状态用图标颜色区分(启用=绿,关闭=红)。
    // 管理员模式下由计划任务承担开机启动,菜单项置灰,引导到选项面板管理。
    let admin_mode = RUN_AS_ADMIN.load(Ordering::Relaxed);
    let auto_start = admin_mode || is_autostart_enabled();
    let autostart_flags = if admin_mode {
        MF_STRING | MF_GRAYED
    } else {
        MF_STRING
    };
    let autostart_label = to_utf16(strings.menu_autostart);
    AppendMenuW(menu, autostart_flags, ID_MENU_AUTOSTART, autostart_label.as_ptr());

    let options_label = to_utf16(strings.menu_options);
    AppendMenuW(menu, MF_STRING, ID_MENU_OPTIONS, options_label.as_ptr());

    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    // 语言子菜单:各语言带互斥勾选,选项显示母语名(Lang::all() 顺序)
    let lang_menu = CreatePopupMenu();
    let cur_lang = *LANGUAGE.lock();
    for (i, lang) in Lang::all().iter().enumerate() {
        let label = to_utf16(lang.display_name());
        let checked = if *lang == cur_lang { MF_CHECKED } else { 0 };
        AppendMenuW(lang_menu, MF_STRING | checked, ID_MENU_LANG_FIRST + i, label.as_ptr());
    }
    let lang_label = to_utf16(strings.menu_language);
    AppendMenuW(menu, MF_POPUP, lang_menu as usize, lang_label.as_ptr());

    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());

    let exit_label = to_utf16(strings.menu_exit);
    AppendMenuW(menu, MF_STRING, ID_MENU_EXIT, exit_label.as_ptr());

    // 给各菜单项挂左侧图标(语言地球/开机启动电源/选项滑杆/退出 X)
    let autostart_icon = if auto_start { MenuIcon::AutostartOn } else { MenuIcon::AutostartOff };
    set_menu_item_icon(menu, ID_MENU_AUTOSTART, menu_icon_bitmap(autostart_icon));
    set_menu_item_icon(menu, ID_MENU_OPTIONS, menu_icon_bitmap(MenuIcon::Options));
    set_menu_item_icon(menu, lang_menu as usize, menu_icon_bitmap(MenuIcon::Language));
    set_menu_item_icon(menu, ID_MENU_EXIT, menu_icon_bitmap(MenuIcon::Exit));

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    // TPM_RETURNCMD:返回值即选中的命令 ID
    // 菜单是模态循环,期间消息循环不派发消息;标记出来避免看门狗误报主线程阻塞
    MENU_OPEN.store(true, Ordering::Relaxed);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    MENU_OPEN.store(false, Ordering::Relaxed);
    DestroyMenu(menu);
    log::info(&format!("[menu] 托盘菜单选择 cmd={cmd}"));

    match cmd as usize {
        ID_MENU_AUTOSTART => {
            if toggle_autostart() {
                log::info(&format!(
                    "[menu] 开机启动已{}",
                    if is_autostart_enabled() { "启用" } else { "关闭" }
                ));
            } else {
                log::warn("[menu] 切换开机启动失败");
                show_error(tr().err_toggle_autostart);
            }
        }
        ID_MENU_OPTIONS => open_options_panel(hwnd),
        ID_MENU_EXIT => {
            set_exit_reason("托盘菜单退出");
            PostQuitMessage(0);
        }
        _ if (cmd as usize) >= ID_MENU_LANG_FIRST && (cmd as usize) < ID_MENU_LANG_FIRST + Lang::all().len() => {
            let idx = (cmd as usize) - ID_MENU_LANG_FIRST;
            if let Some(lang) = Lang::all().get(idx) {
                set_language(*lang);
            }
        }
        _ => {}
    }
    // 让菜单正确关闭的标准做法
    PostMessageW(hwnd, WM_NULL, 0, 0);
}

/// 选项面板已存在时将其置前(必要时先还原最小化),防止被其他窗口覆盖。
/// 托盘点击时调用,替代面板打开期间被屏蔽的菜单弹出,避免误以为托盘点击无效。
///
/// SetForegroundWindow 受前台锁限制,后台进程调用可能被系统拒绝(点击托盘时
/// 由 shell 授予权限,通常成功);先以 topmost 闪烁强制面板回到 z 序最顶层兜底,
/// 再尝试激活抢焦点。
unsafe fn bring_options_to_front() {
    let opt = OPTIONS_HWND.load(Ordering::Relaxed) as HWND;
    if opt.is_null() || IsWindow(opt) == 0 {
        return;
    }
    if IsIconic(opt) != 0 {
        ShowWindow(opt, SW_RESTORE);
    }
    // topmost 闪烁:置顶再解除,不依赖前台权限即可把面板抬到所有普通窗口之上
    SetWindowPos(opt, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    SetWindowPos(opt, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    SetForegroundWindow(opt);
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

/// 刷新托盘 tooltip(语言切换后即时生效)
unsafe fn update_tray_tooltip() {
    let hwnd = TRAY_HWND.load(Ordering::Relaxed) as HWND;
    if hwnd.is_null() {
        return;
    }
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_TIP;
    set_utf16(&mut nid.szTip, tr().tray_tooltip);
    Shell_NotifyIconW(NIM_MODIFY, &nid);
}

// ---------- 托盘菜单图标 ----------

/// 菜单图标尺寸(像素)
const MENU_ICON_SIZE: i32 = 16;
/// 图标主色(品牌蓝,与 build.rs 图标一致)
const ICON_BLUE: [f32; 3] = [0.13, 0.55, 1.0];
/// 地球经纬线亮色
const ICON_LIGHT: [f32; 3] = [0.70, 0.86, 1.0];
/// 开机启动启用色(绿)
const ICON_ON: [f32; 3] = [0.20, 0.75, 0.35];
/// 开机启动禁用色(红)
const ICON_OFF: [f32; 3] = [0.85, 0.28, 0.25];

/// 托盘菜单/选项面板图标种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuIcon {
    /// 语言:地球
    Language,
    /// 开机启动:电源按钮
    Autostart,
    /// 开机启动已启用:绿色电源
    AutostartOn,
    /// 开机启动已关闭:灰色电源
    AutostartOff,
    /// 选项:滑杆
    Options,
    /// 退出:X
    Exit,
    /// 长按延迟:时钟
    Clock,
    /// 排除程序:禁止
    Blocked,
    /// 以管理员身份启动:盾牌
    Shield,
}

/// 直通 alpha 合成器
#[derive(Clone, Copy)]
struct Rgba {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl Rgba {
    fn transparent() -> Self {
        Self {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }
    }

    /// 在自身之上叠加形状(标准 over 合成,直通 alpha)
    fn over(&mut self, r: f32, g: f32, b: f32, a: f32) {
        let da = self.a;
        let oa = a + da * (1.0 - a);
        if oa <= 0.0 {
            self.r = r;
            self.g = g;
            self.b = b;
            self.a = a;
        } else {
            self.r = (r * a + self.r * da * (1.0 - a)) / oa;
            self.g = (g * a + self.g * da * (1.0 - a)) / oa;
            self.b = (b * a + self.b * da * (1.0 - a)) / oa;
            self.a = oa;
        }
    }

    fn to_bgra(self) -> (u8, u8, u8, u8) {
        // 预乘 alpha:Win32 UI 位图(菜单 MIIM_BITMAP / CreateIconIndirect 颜色位图 /
        // AlphaBlend)的 32bpp 合成一律假定预乘。此前输出直通 alpha,半透明像素
        // 被当预乘解读导致颜色溢出饱和——26H1 XAML 菜单下表现为蓝图标泛红边。
        // a=1 时预乘与直通等价,不透明区域(如退出 X)不受影响。
        let a = self.a;
        (
            (self.b * a * 255.0).round() as u8,
            (self.g * a * 255.0).round() as u8,
            (self.r * a * 255.0).round() as u8,
            (a * 255.0).round() as u8,
        )
    }
}

/// 点到点距离
fn dist_pt(x: f32, y: f32, px: f32, py: f32) -> f32 {
    ((x - px) * (x - px) + (y - py) * (y - py)).sqrt()
}

/// 点到线段 (x1,y1)-(x2,y2) 的距离
fn dist_seg(x: f32, y: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let vx = x2 - x1;
    let vy = y2 - y1;
    let len2 = vx * vx + vy * vy;
    let t = if len2 <= 0.0 {
        0.0
    } else {
        (((x - x1) * vx + (y - y1) * vy) / len2).clamp(0.0, 1.0)
    };
    dist_pt(x, y, x1 + vx * t, y1 + vy * t)
}

/// 平滑覆盖:距边缘 half 内全覆盖,half+1 外为零,之间线性
fn cover(d: f32, half: f32) -> f32 {
    (half + 0.5 - d).clamp(0.0, 1.0)
}

/// 实心圆
fn fill_circle(p: &mut Rgba, x: f32, y: f32, cx: f32, cy: f32, r: f32, color: [f32; 3]) {
    let a = cover(dist_pt(x, y, cx, cy), r);
    if a > 0.0 {
        p.over(color[0], color[1], color[2], a);
    }
}

/// 线段
fn fill_line(
    p: &mut Rgba,
    x: f32,
    y: f32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    half: f32,
    color: [f32; 3],
) {
    let a = cover(dist_seg(x, y, x1, y1, x2, y2), half);
    if a > 0.0 {
        p.over(color[0], color[1], color[2], a);
    }
}

/// 绘制地球:蓝圆 + 经纬线 + 左上高光
fn draw_globe(p: &mut Rgba, x: f32, y: f32) {
    const CX: f32 = 7.5;
    const CY: f32 = 7.5;
    const R: f32 = 6.0;
    fill_circle(p, x, y, CX, CY, R, ICON_BLUE);
    // 经纬线仅画在地球圆内
    if dist_pt(x, y, CX, CY) <= R {
        for mx in [5.6, 7.5, 9.4] {
            fill_line(p, x, y, mx, CY - 5.2, mx, CY + 5.2, 0.4, ICON_LIGHT);
        }
        for my in [4.8, 7.5, 10.2] {
            fill_line(p, x, y, CX - 5.2, my, CX + 5.2, my, 0.4, ICON_LIGHT);
        }
    }
    // 左上高光(半透明)
    let a = cover(dist_pt(x, y, 4.8, 4.0), 1.2) * 0.55;
    if a > 0.0 {
        p.over(1.0, 1.0, 1.0, a);
    }
}

/// 绘制电源按钮(指定颜色):顶部开口圆环 + 竖直短杆
fn draw_power_color(p: &mut Rgba, x: f32, y: f32, color: [f32; 3]) {
    const CX: f32 = 7.5;
    const CY: f32 = 8.0;
    const R: f32 = 4.8;
    // 竖直短杆(平头矩形,仅左右边缘抗锯齿,避免圆头呈菱形)
    if (2.0..=5.0).contains(&y) {
        let a = cover((x - 7.5).abs(), 0.7);
        if a > 0.0 {
            p.over(color[0], color[1], color[2], a);
        }
    }
    // 圆环(顶部 -90° ± 35° 开口,避开竖杆区域)
    let d = dist_pt(x, y, CX, CY);
    let ang = (y - CY).atan2(x - CX);
    let in_gap = (ang + core::f32::consts::FRAC_PI_2).abs() < 35f32.to_radians();
    let a = cover((d - R).abs(), 0.6);
    if a > 0.0 && !in_gap {
        p.over(color[0], color[1], color[2], a);
    }
}

/// 绘制电源按钮(品牌蓝):顶部开口圆环 + 竖直短杆
fn draw_power(p: &mut Rgba, x: f32, y: f32) {
    draw_power_color(p, x, y, ICON_BLUE);
}

/// 绘制滑杆:三条轨道 + 三个圆形滑块
fn draw_sliders(p: &mut Rgba, x: f32, y: f32) {
    for ty in [4.5, 8.0, 11.5] {
        fill_line(p, x, y, 3.0, ty, 13.0, ty, 0.4, ICON_BLUE);
    }
    fill_circle(p, x, y, 10.5, 4.5, 1.9, ICON_BLUE);
    fill_circle(p, x, y, 5.5, 8.0, 1.9, ICON_BLUE);
    fill_circle(p, x, y, 11.5, 11.5, 1.9, ICON_BLUE);
}

/// 绘制 X:两条对角粗线
fn draw_exit(p: &mut Rgba, x: f32, y: f32) {
    fill_line(p, x, y, 4.0, 4.0, 12.0, 12.0, 0.9, ICON_BLUE);
    fill_line(p, x, y, 12.0, 4.0, 4.0, 12.0, 0.9, ICON_BLUE);
}

/// 绘制时钟:圆环 + 向上分针 + 向右时针
fn draw_clock(p: &mut Rgba, x: f32, y: f32) {
    const CX: f32 = 7.5;
    const CY: f32 = 7.5;
    const R: f32 = 5.5;
    let d = dist_pt(x, y, CX, CY);
    let a = cover((d - R).abs(), 0.6);
    if a > 0.0 {
        p.over(ICON_BLUE[0], ICON_BLUE[1], ICON_BLUE[2], a);
    }
    // 分针(向上)
    fill_line(p, x, y, CX, CY, CX, 3.5, 0.4, ICON_BLUE);
    // 时针(向右)
    fill_line(p, x, y, CX, CY, 11.0, CY, 0.5, ICON_BLUE);
}

/// 绘制禁止:圆环 + 对角斜杠
fn draw_blocked(p: &mut Rgba, x: f32, y: f32) {
    const CX: f32 = 7.5;
    const CY: f32 = 7.5;
    const R: f32 = 5.5;
    let d = dist_pt(x, y, CX, CY);
    let a = cover((d - R).abs(), 0.7);
    if a > 0.0 {
        p.over(ICON_BLUE[0], ICON_BLUE[1], ICON_BLUE[2], a);
    }
    // 斜杠:右上到左下
    fill_line(p, x, y, 12.0, 4.0, 4.0, 12.0, 0.6, ICON_BLUE);
}

/// 绘制盾牌:顶部横梁 + 两侧斜边下收成尖底 + 内部对勾(代表权限)
fn draw_shield(p: &mut Rgba, x: f32, y: f32) {
    // 顶部横梁
    fill_line(p, x, y, 4.0, 3.0, 12.0, 3.0, 0.6, ICON_BLUE);
    // 左右斜边(收于底部尖点)
    fill_line(p, x, y, 4.0, 3.0, 7.5, 13.0, 0.6, ICON_BLUE);
    fill_line(p, x, y, 12.0, 3.0, 7.5, 13.0, 0.6, ICON_BLUE);
    // 内部对勾
    fill_line(p, x, y, 5.5, 7.8, 7.2, 9.4, 0.55, ICON_BLUE);
    fill_line(p, x, y, 7.2, 9.4, 10.2, 6.2, 0.55, ICON_BLUE);
}

/// 计算 16x16 图标某像素的 BGRA(自顶向下行序,像素中心在 +0.5)
fn menu_icon_pixel(kind: MenuIcon, x: f32, y: f32) -> (u8, u8, u8, u8) {
    let mut p = Rgba::transparent();
    match kind {
        MenuIcon::Language => draw_globe(&mut p, x, y),
        MenuIcon::Autostart => draw_power(&mut p, x, y),
        MenuIcon::AutostartOn => draw_power_color(&mut p, x, y, ICON_ON),
        MenuIcon::AutostartOff => draw_power_color(&mut p, x, y, ICON_OFF),
        MenuIcon::Options => draw_sliders(&mut p, x, y),
        MenuIcon::Exit => draw_exit(&mut p, x, y),
        MenuIcon::Clock => draw_clock(&mut p, x, y),
        MenuIcon::Blocked => draw_blocked(&mut p, x, y),
        MenuIcon::Shield => draw_shield(&mut p, x, y),
    }
    p.to_bgra()
}

/// 绘制 16x16 菜单图标像素(BGRA,自顶向下)
fn draw_menu_icon_pixels(kind: MenuIcon) -> Vec<u8> {
    let n = (MENU_ICON_SIZE * MENU_ICON_SIZE * 4) as usize;
    let mut out = vec![0u8; n];
    for y in 0..MENU_ICON_SIZE {
        for x in 0..MENU_ICON_SIZE {
            let (b, g, r, a) = menu_icon_pixel(kind, x as f32 + 0.5, y as f32 + 0.5);
            let i = ((y * MENU_ICON_SIZE + x) * 4) as usize;
            out[i] = b;
            out[i + 1] = g;
            out[i + 2] = r;
            out[i + 3] = a;
        }
    }
    out
}

/// 菜单图标位图缓存(按 MenuIcon 顺序索引,0 = 未创建)
static MENU_ICON_BITMAPS: Mutex<[usize; 9]> = Mutex::new([0; 9]);

/// 惰性创建并缓存指定菜单图标位图
fn menu_icon_bitmap(kind: MenuIcon) -> HBITMAP {
    let mut cache = MENU_ICON_BITMAPS.lock();
    let slot = &mut cache[kind as usize];
    if *slot != 0 {
        return *slot as HBITMAP;
    }
    let hbmp = unsafe { create_menu_icon_bitmap(kind) };
    *slot = hbmp as usize;
    hbmp
}

/// 创建 16x16 32bpp 菜单图标位图(自顶向下行序),失败返回 null
unsafe fn create_menu_icon_bitmap(kind: MenuIcon) -> HBITMAP {
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = MENU_ICON_SIZE;
    bmi.bmiHeader.biHeight = -MENU_ICON_SIZE; // 负数 = 自顶向下行序
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let hbmp = CreateDIBSection(
        std::ptr::null_mut(),
        &bmi,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    if hbmp.is_null() || bits.is_null() {
        return std::ptr::null_mut();
    }
    let pixels = draw_menu_icon_pixels(kind);
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
    hbmp
}

/// 销毁全部菜单图标位图(进程退出时调用)
fn destroy_menu_icon_bitmaps() {
    let mut cache = MENU_ICON_BITMAPS.lock();
    for slot in cache.iter_mut() {
        if *slot != 0 {
            unsafe { DeleteObject(*slot as HBITMAP) };
            *slot = 0;
        }
    }
}

/// 选项面板标签图标 HICON 缓存(按 MenuIcon 顺序索引,0 = 未创建)
static PANEL_ICON_ICONS: Mutex<[usize; 9]> = Mutex::new([0; 9]);

/// 惰性创建并缓存面板标签图标 HICON
fn panel_icon_hicon(kind: MenuIcon) -> HICON {
    let mut cache = PANEL_ICON_ICONS.lock();
    let slot = &mut cache[kind as usize];
    if *slot != 0 {
        return *slot as HICON;
    }
    let icon = unsafe { create_panel_icon(kind) };
    *slot = icon as usize;
    icon
}

/// 从图标像素创建 HICON(32bpp 颜色位图 + 全零单色掩码,alpha 控制透明)
unsafe fn create_panel_icon(kind: MenuIcon) -> HICON {
    let color = create_menu_icon_bitmap(kind);
    if color.is_null() {
        return std::ptr::null_mut();
    }
    // 全零单色掩码:16x16 @1bpp,每行按 4 字节对齐
    let zero_bits = [0u8; 16 * 4];
    let mask = CreateBitmap(
        MENU_ICON_SIZE,
        MENU_ICON_SIZE,
        1,
        1,
        zero_bits.as_ptr() as *const core::ffi::c_void,
    );
    if mask.is_null() {
        DeleteObject(color);
        return std::ptr::null_mut();
    }
    let mut ii: ICONINFO = std::mem::zeroed();
    ii.fIcon = 1;
    ii.hbmColor = color;
    ii.hbmMask = mask;
    let icon = CreateIconIndirect(&ii);
    // CreateIconIndirect 复制位图,可安全释放源位图
    DeleteObject(color);
    DeleteObject(mask);
    icon
}

/// 销毁全部面板标签图标(进程退出时调用)
fn destroy_panel_icons() {
    let mut cache = PANEL_ICON_ICONS.lock();
    for slot in cache.iter_mut() {
        if *slot != 0 {
            unsafe { DestroyIcon(*slot as HICON) };
            *slot = 0;
        }
    }
}

/// 给菜单项设置左侧图标(MIIM_BITMAP,图标槽独立于勾选标记)
unsafe fn set_menu_item_icon(menu: HMENU, cmd: usize, hbmp: HBITMAP) {
    if hbmp.is_null() {
        return;
    }
    let mut mii: MENUITEMINFOW = std::mem::zeroed();
    mii.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
    mii.fMask = MIIM_BITMAP;
    mii.hbmpItem = hbmp;
    SetMenuItemInfoW(menu, cmd as u32, 0, &mii);
}

// ---------- 注册表通用读写(参数化,便于测试) ----------

/// 读取 REG_SZ 值,不存在或非 REG_SZ 返回 None
fn reg_read_value(root: HKEY, subkey: &str, name: &str) -> Option<String> {
    let subkey_w = to_utf16(subkey);
    let name_w = to_utf16(name);
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        let status = RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_QUERY_VALUE, &mut key);
        if status != ERROR_SUCCESS || key.is_null() {
            return None;
        }
        let mut size: u32 = 0;
        let status = RegQueryValueExW(
            key,
            name_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        );
        if status != ERROR_SUCCESS {
            RegCloseKey(key);
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let mut value_type: REG_VALUE_TYPE = 0;
        let status = RegQueryValueExW(
            key,
            name_w.as_ptr(),
            std::ptr::null(),
            &mut value_type,
            buf.as_mut_ptr(),
            &mut size,
        );
        RegCloseKey(key);
        if status != ERROR_SUCCESS || value_type != REG_SZ {
            return None;
        }
        let stored = String::from_utf16_lossy(
            buf.as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>()
                .as_slice(),
        );
        Some(stored.trim_end_matches('\0').to_string())
    }
}

/// 写入 REG_SZ 值(打开或创建子键),返回是否成功
fn reg_write_value(root: HKEY, subkey: &str, name: &str, value: &str) -> bool {
    let subkey_w = to_utf16(subkey);
    let name_w = to_utf16(name);
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        let status = RegCreateKeyExW(
            root,
            subkey_w.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        );
        if status != ERROR_SUCCESS || key.is_null() {
            return false;
        }
        let mut wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let written = RegSetValueExW(
            key,
            name_w.as_ptr(),
            0,
            REG_SZ,
            wide.as_mut_ptr() as *const u8,
            (wide.len() * 2) as u32,
        );
        RegCloseKey(key);
        written == ERROR_SUCCESS
    }
}

/// 删除值,值不存在也视作成功
fn reg_delete_value(root: HKEY, subkey: &str, name: &str) -> bool {
    let subkey_w = to_utf16(subkey);
    let name_w = to_utf16(name);
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        let status = RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_SET_VALUE, &mut key);
        if status != ERROR_SUCCESS || key.is_null() {
            return false;
        }
        let status = RegDeleteValueW(key, name_w.as_ptr());
        RegCloseKey(key);
        status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND
    }
}

// ---------- 开机自启动 ----------

/// 查询当前 exe 路径(注册表值内容)
fn current_exe_quoted() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    format!("\"{}\"", exe.display())
}

/// 自启动是否已开启:Run 键下存在且指向当前 exe
fn is_autostart_enabled() -> bool {
    reg_read_value(HKEY_CURRENT_USER, AUTOSTART_KEY, AUTOSTART_VALUE_NAME)
        .as_deref()
        == Some(current_exe_quoted().as_str())
}

/// 切换自启动状态,返回是否成功
fn toggle_autostart() -> bool {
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
fn is_elevated() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// 当前 exe 绝对路径(不带引号)
fn current_exe_path() -> String {
    std::env::current_exe()
        .unwrap_or_default()
        .display()
        .to_string()
}

/// 同步执行 schtasks 并返回进程退出码是否为 0(隐藏控制台窗口)
fn run_schtasks(args: &str) -> bool {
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
fn scheduled_task_exists() -> bool {
    run_schtasks(&format!("/Query /TN \"{ELEVATED_TASK_NAME}\""))
}

/// 创建开机提权启动计划任务(登录时以最高权限运行;仅提权上下文可成功)
fn create_scheduled_task() -> bool {
    let exe = current_exe_path();
    run_schtasks(&format!(
        "/Create /F /SC ONLOGON /RL HIGHEST /TN \"{ELEVATED_TASK_NAME}\" /TR \"{exe}\""
    ))
}

/// 删除开机提权启动计划任务(仅提权上下文可成功)
fn delete_scheduled_task() -> bool {
    run_schtasks(&format!("/Delete /F /TN \"{ELEVATED_TASK_NAME}\""))
}

/// 提权实例启动时的任务协调:配置要求管理员模式但任务缺失则补建(幂等)。
/// 创建失败返回 false(非致命,调用方提示后继续以管理员运行)。
unsafe fn ensure_scheduled_task() {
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
fn restart_elevated() -> bool {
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
fn restart_unelevated() -> bool {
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

// ---------- 长按阈值设置(config.toml 持久化) ----------

/// 解析长按阈值输入:100-5000 范围内的整数(允许首尾空白),非法返回 None
fn parse_long_press_ms(s: &str) -> Option<u32> {
    let v = s.trim().parse::<u32>().ok()?;
    (config::MIN_LONG_PRESS_MS..=config::MAX_LONG_PRESS_MS)
        .contains(&v)
        .then_some(v)
}

/// 配置文件路径:exe 所在目录下的 config.toml(portable,安装目录用户可写)
fn config_path() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|p| p.join("config.toml"))
}

// ---------- 诊断辅助 ----------

/// 读取 REG_DWORD(HKCU\Control Panel\Desktop\LowLevelHooksTimeout 等)
fn reg_read_dword(root: HKEY, subkey: &str, name: &str) -> Option<u32> {
    unsafe {
        let subkey_w = to_utf16(subkey);
        let name_w = to_utf16(name);
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) != ERROR_SUCCESS
            || key.is_null()
        {
            return None;
        }
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let mut value_type: REG_VALUE_TYPE = 0;
        let status = RegQueryValueExW(
            key,
            name_w.as_ptr(),
            std::ptr::null(),
            &mut value_type,
            &mut value as *mut u32 as *mut u8,
            &mut size,
        );
        RegCloseKey(key);
        (status == ERROR_SUCCESS && value_type == REG_DWORD && size == 4).then_some(value)
    }
}

/// 前台窗口所属进程是否提权(UIPI 下提权窗口的键盘输入不会到达本钩子)
fn process_is_elevated(pid: u32) -> bool {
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
fn foreground_process_info() -> Option<(String, bool)> {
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
fn caps_lock_on() -> bool {
    unsafe { GetKeyState(VK_CAPITAL as i32) & 1 != 0 }
}

/// 记录上一会话如何结束(启动时最先写,便于判断上次是否异常消失)
fn log_previous_session(prev: Option<log::PreviousSession>) {
    match prev {
        Some(p) if p.clean() => log::info(&format!("[session] {}", p.summary())),
        Some(p) => log::warn(&format!("[session] {}", p.summary())),
        None => log::info("[session] 无历史日志(首次运行或日志已轮转)"),
    }
}

// ---------- 崩溃取证 ----------

/// 未处理异常过滤器:记录异常码与地址,写 minidump 后交还系统(WER)
unsafe extern "system" fn unhandled_exception_filter(info: *const EXCEPTION_POINTERS) -> i32 {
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
unsafe fn write_crash_dump(info: *const EXCEPTION_POINTERS) -> Option<std::path::PathBuf> {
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

// ---------- 选项面板 ----------

/// 注册选项面板窗口类(独立 WndProc 处理面板消息)
unsafe fn register_options_window_class(hmod: *mut core::ffi::c_void) -> bool {
    let class_name = to_utf16(OPTIONS_WINDOW_CLASS);
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(options_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hmod,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        // 白色客户区背景,与控件底色一致(控件背景画刷见 WM_CTLCOLORSTATIC)
        hbrBackground: GetStockObject(WHITE_BRUSH) as HBRUSH,
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    RegisterClassW(&wc) != 0
}

/// 打开选项面板:加载当前设置到控件,创建并居中显示窗口
unsafe fn open_options_panel(owner: HWND) {
    if OPTIONS_OPEN.load(Ordering::Relaxed) {
        return;
    }
    let hmod = GetModuleHandleW(std::ptr::null::<u16>());
    let class_name = to_utf16(OPTIONS_WINDOW_CLASS);
    let title = to_utf16(tr().panel_title);
    const H: i32 = 420;
    // 面板宽度随当前语言最宽标签自适应:输入列必须保住 PANEL_MIN_INPUT_W,
    // 过长标签(俄语等)通过加宽面板容纳,而非截断或把输入列挤出面板
    let max_label = measure_max_label_width();
    // 所需客户区宽 = 左缘16 + 图标16/间隙6 后的 label_x + 标签 + 问号(4+16) + 列距12 + 输入列 + 右缘16
    let need_client = (16 + 16 + 6) + max_label + (4 + 16 + 12) + PANEL_MIN_INPUT_W + 16;
    let win_w = (need_client + PANEL_NONCLIENT_W).max(PANEL_MIN_W);
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let sh = GetSystemMetrics(SM_CYSCREEN);
    // 宽度不超出当前屏幕(多显示器取主屏校验,极端窄屏时宁可被 create_options_controls 收缩标签)
    let win_w = win_w.min(sw);

    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        title.as_ptr(),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        (sw - win_w) / 2,
        (sh - H) / 2,
        win_w,
        H,
        owner,
        std::ptr::null_mut(),
        hmod,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        show_error(&tpl(tr().err_create_options_window, &[&GetLastError()]));
        return;
    }
    OPTIONS_OPEN.store(true, Ordering::Relaxed);
    OPTIONS_HWND.store(hwnd as usize, Ordering::Relaxed);
    log::info(&format!("打开选项面板 hwnd={hwnd:?}"));
    create_options_controls(hwnd, hmod);
    // 标题栏图标与程序托盘图标一致
    if let Some(icon) = load_app_icon() {
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, icon as LPARAM);
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon as LPARAM);
    }
    ShowWindow(hwnd, SW_SHOW);
}

/// 给控件设为系统默认 GUI 字体(否则中文可能以旧字体渲染)
unsafe fn set_control_font(hwnd: HWND) {
    let font = GetStockObject(DEFAULT_GUI_FONT);
    SendMessageW(hwnd, WM_SETFONT, font as usize as WPARAM, 1 as LPARAM);
}

/// 创建问号帮助图标(16x16 "?" 文本居中,不依赖图标 API,任何环境必然可见)
unsafe fn create_help_icon(
    parent: HWND,
    hmod: *mut core::ffi::c_void,
    ctrl_id: usize,
    x: i32,
    y: i32,
) -> HWND {
    let class = to_utf16("Static");
    let text = to_utf16("?");
    let help = CreateWindowExW(
        0,
        class.as_ptr(),
        text.as_ptr(),
        WS_CHILD | WS_VISIBLE | SS_CENTER | SS_CENTERIMAGE | SS_NOTIFY,
        x,
        y,
        16,
        16,
        parent,
        (ctrl_id as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !help.is_null() {
        set_control_font(help);
    }
    help
}

/// 创建设置行左侧标签图标(16x16 SS_ICON Static 显示面板图标 HICON)
unsafe fn create_label_icon(
    parent: HWND,
    hmod: *mut core::ffi::c_void,
    kind: MenuIcon,
    x: i32,
    y: i32,
) -> HWND {
    let class = to_utf16("Static");
    let hwnd = CreateWindowExW(
        0,
        class.as_ptr(),
        std::ptr::null(),
        WS_CHILD | WS_VISIBLE | SS_ICON,
        x,
        y,
        MENU_ICON_SIZE,
        MENU_ICON_SIZE,
        parent,
        std::ptr::null_mut(),
        hmod,
        std::ptr::null_mut(),
    );
    let icon = panel_icon_hicon(kind);
    if !hwnd.is_null() && !icon.is_null() {
        SendMessageW(hwnd, STM_SETICON, icon as WPARAM, 0 as LPARAM);
    }
    hwnd
}

/// 在说明栏显示指定问号的说明文本(其他问号文本互斥,直接覆盖)
unsafe fn show_help_bar(parent: HWND, ctrl_id: usize) {
    let strings = tr();
    let text = match ctrl_id {
        ID_OPT_HELP_AUTOSTART => strings.help_autostart,
        ID_OPT_HELP_DELAY => strings.help_delay,
        ID_OPT_HELP_EXCLUDE => strings.help_exclude,
        ID_OPT_HELP_RUN_AS_ADMIN => strings.help_run_as_admin,
        _ => return,
    };
    let bar = GetDlgItem(parent, ID_OPT_HELP_BAR as i32);
    let w = to_utf16(text);
    SetWindowTextW(bar, w.as_ptr());
    ShowWindow(bar, SW_SHOW);
}

/// 隐藏说明栏
unsafe fn hide_help_bar(parent: HWND) {
    let bar = GetDlgItem(parent, ID_OPT_HELP_BAR as i32);
    ShowWindow(bar, SW_HIDE);
}

/// 点击问号:固定显示对应说明,再次点击(或点击其他问号)时切换隐藏
unsafe fn on_help_icon_click(parent: HWND, ctrl_id: usize) {
    {
        let mut pinned = HELP_PINNED.lock();
        if *pinned == Some(ctrl_id) {
            *pinned = None;
            drop(pinned);
            hide_help_bar(parent);
            log::info(&format!("帮助说明已隐藏: ctrl_id={ctrl_id}"));
            return;
        }
        *pinned = Some(ctrl_id);
    }
    show_help_bar(parent, ctrl_id);
    log::info(&format!("帮助说明固定显示: ctrl_id={ctrl_id}"));
}

/// 子类化问号图标控件:悬浮(WM_MOUSEMOVE)显示说明栏,移开(WM_MOUSELEAVE)隐藏,
/// 点击固定期间保持显示。
unsafe fn subclass_help_icon(help: HWND) {
    if ORIG_STATIC_PROC.load(Ordering::Relaxed) == 0 {
        let cls = GetClassLongPtrW(help, GCLP_WNDPROC) as usize;
        ORIG_STATIC_PROC.store(cls, Ordering::Relaxed);
    }
    SetWindowLongPtrW(help, GWLP_WNDPROC, help_icon_subproc as *const () as isize);
}

/// 问号图标子类化窗口过程
unsafe extern "system" fn help_icon_subproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let original = ORIG_STATIC_PROC.load(Ordering::Relaxed) as isize;
    match msg {
        WM_MOUSEMOVE => {
            let parent = GetParent(hwnd);
            if !parent.is_null() {
                show_help_bar(parent, GetDlgCtrlID(hwnd) as usize);
                // 一次性登记鼠标离开通知,每次 move 需重新登记
                let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
                tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
                tme.dwFlags = TME_LEAVE;
                tme.hwndTrack = hwnd;
                TrackMouseEvent(&mut tme);
            }
            0
        }
        WM_MOUSELEAVE => {
            let pinned_now = *HELP_PINNED.lock();
            if pinned_now != Some(GetDlgCtrlID(hwnd) as usize) {
                hide_help_bar(GetParent(hwnd));
            }
            0
        }
        _ => {
            if original == 0 {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            CallWindowProcW(std::mem::transmute(original), hwnd, msg, wparam, lparam)
        }
    }
}


/// 自绘保存按钮:品牌蓝圆角扁平钮(BS_OWNERDRAW,父窗口 WM_DRAWITEM 调用)。
/// state: 0 正常 / 2 按下 / 1 悬停(兼容旧值,owner-draw 未使用——按下由系统
/// itemState 判定,悬停如需要可后续接 ODS_HOTLIGHT)。白色文字居中。
unsafe fn draw_save_button(hdc: HDC, hwnd: HWND, state: u8) {
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let color = match state {
        2 => 0x00C86E23u32, // 按下:更深的品牌蓝
        1 => 0x00F0963Cu32, // 悬停:更亮的品牌蓝
        _ => 0x00E67E2Du32, // 正常:品牌蓝 #2D7EE6
    };
    let brush = CreateSolidBrush(color);
    let old = SelectObject(hdc, brush);
    RoundRect(hdc, rc.left, rc.top, rc.right + 1, rc.bottom + 1, 12, 12);
    SelectObject(hdc, old);
    DeleteObject(brush);

    // 居中白色标签
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, 0x00FFFFFF);
    let old_font = SelectObject(hdc, GetStockObject(DEFAULT_GUI_FONT));
    let label = to_utf16(tr().save);
    let mut trect = rc;
    InflateRect(&mut trect, -8, -4);
    DrawTextW(
        hdc,
        label.as_ptr(),
        label.len() as i32 - 1,
        &mut trect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(hdc, old_font);
}

/// 输入列(勾选框/延迟输入框/排除框/下拉框)需保有的最小宽度(像素)。
/// 过长的选项标签(俄语等)不得把输入列挤出面板,取面板自适应宽度与标签上限的较小者。
const PANEL_MIN_INPUT_W: i32 = 200;
/// 面板外框相对于客户区的额外宽度(左右边框之和)。
const PANEL_NONCLIENT_W: i32 = 16;
/// 面板外框最小宽度(保持既有紧凑尺寸)。
const PANEL_MIN_W: i32 = 440;

/// 测量当前语言下最宽标签的像素宽度(与实际控件相同字体/DPI,
/// GetDC(NULL) 取主屏 DC——面板按主屏居中,DPI 一致)。
/// 全部测量失败时回退固定宽度 130。
unsafe fn measure_max_label_width() -> i32 {
    let dc = GetDC(std::ptr::null_mut());
    let old_font = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
    let strings = tr();
    let titles = [
        strings.label_autostart,
        strings.label_run_as_admin,
        strings.label_delay,
        strings.label_exclude,
        strings.label_language,
    ];
    let mut text_size: SIZE = std::mem::zeroed();
    let mut max_label = 0i32;
    for title in titles {
        if GetTextExtentPoint32W(
            dc,
            to_utf16(title).as_ptr(),
            title.encode_utf16().count() as i32,
            &mut text_size,
        ) != 0
        {
            max_label = max_label.max(text_size.cx);
        }
    }
    SelectObject(dc, old_font);
    ReleaseDC(std::ptr::null_mut(), dc);
    if max_label <= 0 {
        max_label = 130;
    }
    max_label
}

/// 选项面板横向布局计算结果。
struct OptionsLayout {
    max_label: i32,
    help_x: i32,
    right_x: i32,
    right_w: i32,
}

/// 依据客户区宽与最宽标签像素宽计算面板横向布局。
/// 输入列必须保住 PANEL_MIN_INPUT_W:过长的标签(俄语等)会被收缩到
/// 输入列最小宽之前的余量,绝不把输入控件挤出面板右缘。
fn compute_options_layout(client_w: i32, max_label_in: i32) -> OptionsLayout {
    const ICON_W: i32 = 16;
    const ICON_GAP: i32 = 6;
    const HELP_W: i32 = 16;
    const HELP_GAP: i32 = 4;
    const COL_GAP: i32 = 12;
    let label_x = 16 + ICON_W + ICON_GAP;
    let label_cap = client_w - 16 - label_x - (HELP_GAP + HELP_W + COL_GAP) - PANEL_MIN_INPUT_W;
    let max_label = if label_cap > 0 && max_label_in > label_cap {
        label_cap
    } else {
        max_label_in
    };
    let help_x = label_x + max_label + HELP_GAP;
    let right_x = help_x + HELP_W + COL_GAP;
    // 输入列已由 label_cap 保证不为负,这里 max(0) 仅作兜底防极端情况
    let right_w = (client_w - 16 - right_x).max(0);
    OptionsLayout {
        max_label,
        help_x,
        right_x,
        right_w,
    }
}

/// 创建选项面板子控件。
/// 布局:左侧固定宽度名称列(左对齐)+ 问号帮助图标 + 右侧占满剩余空间的输入列;
/// 说明文字默认隐藏,悬浮/点击问号时通过工具提示显示;版本号位于底部左侧。
unsafe fn create_options_controls(parent: HWND, hmod: *mut core::ffi::c_void) {
    let button_class = to_utf16("Button");
    let edit_class = to_utf16("Edit");
    let static_class = to_utf16("Static");
    let combo_class = to_utf16("ComboBox");
    let strings = tr();

    // 运行时测量最宽标题的像素宽度(按实际字体/DPI),左侧列宽随内容而定
    let max_label = measure_max_label_width();
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(parent, &mut client);
    // 输入列必须保住最小宽度:过长标签(俄语等)被 compute_options_layout 收缩,
    // 或面板整体加宽,绝不把输入控件挤出面板右缘
    let lay = compute_options_layout(client.right, max_label);
    let label_x = 16 + 16 + 6; // 左缘16 + 图标16 + 间隙6
    let help_x = lay.help_x;
    let right_x = lay.right_x;
    let right_w = lay.right_w;
    log::info(&format!(
        "选项面板布局: 客户区宽={} 标题宽={} 问号x={help_x} 输入列x={right_x} 宽={right_w}",
        client.right, lay.max_label
    ));


    // 行 1:名称(左对齐)+ 问号 + 无字勾选框
    create_label_icon(parent, hmod, MenuIcon::Autostart, 16, 22);
    let check_label = to_utf16(strings.label_autostart);
    let label1 = CreateWindowExW(
        0,
        static_class.as_ptr(),
        check_label.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        label_x,
        22,
        max_label,
        20,
        parent,
        std::ptr::null_mut(),
        hmod,
        std::ptr::null_mut(),
    );
    if !label1.is_null() {
        set_control_font(label1);
    }

    let help1 = create_help_icon(parent, hmod, ID_OPT_HELP_AUTOSTART, help_x, 22);
    if !help1.is_null() {
        subclass_help_icon(help1);
    }

    let check = CreateWindowExW(
        0,
        button_class.as_ptr(),
        std::ptr::null(),
        // BS_AUTOCHECKBOX:点击自动切换勾选;BS_CHECKBOX 需父窗口手动切换,会导致点击无反应
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        right_x,
        20,
        24,
        24,
        parent,
        (ID_OPT_CHECK_AUTOSTART as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !check.is_null() {
        set_control_font(check);
        // 初始勾选状态与注册表一致;管理员模式下由计划任务承担开机启动,联动勾选
        if is_autostart_enabled() || RUN_AS_ADMIN.load(Ordering::Relaxed) {
            SendMessageW(check, BM_SETCHECK, BST_CHECKED as WPARAM, 0 as LPARAM);
        }
    }

    // 行 2:以管理员身份启动:名称 + 问号 + 勾选框
    create_label_icon(parent, hmod, MenuIcon::Shield, 16, 58);
    let admin_label_text = to_utf16(strings.label_run_as_admin);
    let admin_label = CreateWindowExW(
        0,
        static_class.as_ptr(),
        admin_label_text.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        label_x,
        58,
        max_label,
        20,
        parent,
        std::ptr::null_mut(),
        hmod,
        std::ptr::null_mut(),
    );
    if !admin_label.is_null() {
        set_control_font(admin_label);
    }

    let admin_help = create_help_icon(parent, hmod, ID_OPT_HELP_RUN_AS_ADMIN, help_x, 58);
    if !admin_help.is_null() {
        subclass_help_icon(admin_help);
    }

    let admin_check = CreateWindowExW(
        0,
        button_class.as_ptr(),
        std::ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        right_x,
        56,
        24,
        24,
        parent,
        (ID_OPT_CHECK_RUN_AS_ADMIN as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !admin_check.is_null() {
        set_control_font(admin_check);
        // 初始勾选状态与配置一致(期望态)
        if RUN_AS_ADMIN.load(Ordering::Relaxed) {
            SendMessageW(admin_check, BM_SETCHECK, BST_CHECKED as WPARAM, 0 as LPARAM);
        }
    }

    // 行 3:名称(左对齐)+ 问号 + 延迟输入框
    create_label_icon(parent, hmod, MenuIcon::Clock, 16, 94);
    let label_text = to_utf16(strings.label_delay);
    let label = CreateWindowExW(
        0,
        static_class.as_ptr(),
        label_text.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        label_x,
        94,
        max_label,
        20,
        parent,
        std::ptr::null_mut(),
        hmod,
        std::ptr::null_mut(),
    );
    if !label.is_null() {
        set_control_font(label);
    }

    let help2 = create_help_icon(parent, hmod, ID_OPT_HELP_DELAY, help_x, 94);
    if !help2.is_null() {
        subclass_help_icon(help2);
    }

    let cur_ms = *LONG_PRESS_MS.lock();
    let cur_text = to_utf16(&cur_ms.to_string());
    let edit = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        edit_class.as_ptr(),
        cur_text.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32,
        right_x,
        92,
        right_w,
        24,
        parent,
        (ID_OPT_EDIT_DELAY as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !edit.is_null() {
        set_control_font(edit);
    }

    // 行 4:名称(左对齐)+ 问号 + 排除程序多行输入框
    create_label_icon(parent, hmod, MenuIcon::Blocked, 16, 130);
    let exclude_label_text = to_utf16(strings.label_exclude);
    let label3 = CreateWindowExW(
        0,
        static_class.as_ptr(),
        exclude_label_text.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        label_x,
        130,
        max_label,
        20,
        parent,
        std::ptr::null_mut(),
        hmod,
        std::ptr::null_mut(),
    );
    if !label3.is_null() {
        set_control_font(label3);
    }

    let help3 = create_help_icon(parent, hmod, ID_OPT_HELP_EXCLUDE, help_x, 130);
    if !help3.is_null() {
        subclass_help_icon(help3);
    }

    let cur_exclude = EXCLUDE_PROCESSES.lock().join("\r\n");
    let cur_exclude_text = to_utf16(&cur_exclude);
    let edit2 = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        edit_class.as_ptr(),
        cur_exclude_text.as_ptr(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL as u32
            | ES_MULTILINE as u32
            | ES_AUTOVSCROLL as u32
            | ES_WANTRETURN as u32,
        right_x,
        128,
        right_w,
        68,
        parent,
        (ID_OPT_EDIT_EXCLUDE as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !edit2.is_null() {
        set_control_font(edit2);
    }

    // 行 5:名称(左对齐)+ 语言下拉框(选项显示母语名,选中项即当前语言)
    create_label_icon(parent, hmod, MenuIcon::Language, 16, 202);
    let lang_label_text = to_utf16(strings.label_language);
    let label4 = CreateWindowExW(
        0,
        static_class.as_ptr(),
        lang_label_text.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        label_x,
        202,
        max_label,
        20,
        parent,
        std::ptr::null_mut(),
        hmod,
        std::ptr::null_mut(),
    );
    if !label4.is_null() {
        set_control_font(label4);
    }

    let combo = CreateWindowExW(
        0,
        combo_class.as_ptr(),
        std::ptr::null(),
        // CBS_DROPDOWNLIST + CBS_HASSTRINGS:下拉列表由控件自存字符串并绘制
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST as u32 | CBS_HASSTRINGS as u32
            | WS_VSCROLL as u32,
        right_x,
        200,
        right_w,
        200,
        parent,
        (ID_OPT_COMBO_LANGUAGE as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !combo.is_null() {
        set_control_font(combo);
        let cur_lang = *LANGUAGE.lock();
        let mut select_idx = 0usize;
        for (i, lang) in Lang::all().iter().enumerate() {
            let item = to_utf16(lang.display_name());
            SendMessageW(combo, CB_ADDSTRING, i as WPARAM, item.as_ptr() as LPARAM);
            if *lang == cur_lang {
                select_idx = i;
            }
        }
        SendMessageW(combo, CB_SETCURSEL, select_idx as WPARAM, 0 as LPARAM);
    }

    // 说明栏:只读多行文本,点击/悬浮问号时在此显示对应说明,默认隐藏
    let bar = CreateWindowExW(
        0,
        edit_class.as_ptr(),
        std::ptr::null(),
        WS_CHILD | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
        16,
        260,
        408,
        44,
        parent,
        (ID_OPT_HELP_BAR as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !bar.is_null() {
        set_control_font(bar);
        ShowWindow(bar, SW_HIDE);
    }

    // 版本号:底部左侧灰色小字(env! 与 Cargo.toml 同步)
    let ver_text = to_utf16(&tpl(strings.version_template, &[&env!("CARGO_PKG_VERSION")]));
    let ver = CreateWindowExW(
        0,
        static_class.as_ptr(),
        ver_text.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        16,
        328,
        200,
        20,
        parent,
        (ID_OPT_VERSION as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !ver.is_null() {
        set_control_font(ver);
    }

    // 版权/MIT 许可:版本号下方灰色小字(与 LICENSE 一致,版权归 AlanHawking)
    let cpr_text = to_utf16("© 2026 AlanHawking · MIT License");
    let cpr = CreateWindowExW(
        0,
        static_class.as_ptr(),
        cpr_text.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        16,
        348,
        300,
        16,
        parent,
        (ID_OPT_COPYRIGHT as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !cpr.is_null() {
        set_control_font(cpr);
    }

    // 保存按钮(右下角,右/下边距 24)
    // BS_OWNERDRAW:自绘由父窗口 WM_DRAWITEM 完成,系统不再绘制任何 pressed/focus
    // 视觉。若用普通按钮自绘需拦截 WM_LBUTTONDOWN 的原始绘制,按下会闪现系统样式。
    let save_label = to_utf16(strings.save);
    let save = CreateWindowExW(
        0,
        button_class.as_ptr(),
        save_label.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        client.right - 24 - 80,
        328,
        80,
        28,
        parent,
        (ID_OPT_SAVE as usize) as *mut core::ffi::c_void,
        hmod,
        std::ptr::null_mut(),
    );
    if !save.is_null() {
        set_control_font(save);
    }
}

/// 选项面板窗口过程:保存按钮、关闭处理
unsafe extern "system" fn options_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = (wparam as usize) & 0xffff;
            let code = ((wparam as usize) >> 16) & 0xffff;
            if id == ID_OPT_SAVE && code as u32 == BN_CLICKED {
                save_options(hwnd);
            } else if code as u32 == BN_CLICKED
                && (id == ID_OPT_HELP_AUTOSTART
                    || id == ID_OPT_HELP_DELAY
                    || id == ID_OPT_HELP_EXCLUDE
                    || id == ID_OPT_HELP_RUN_AS_ADMIN)
            {
                // 问号图标点击:固定显示/隐藏说明(静态控件通知码 STN_CLICKED=0 与 BN_CLICKED 相同)
                on_help_icon_click(hwnd, id);
            }
            0
        }
        // 保存按钮为 BS_OWNERDRAW:所有绘制(含按下/悬停/焦点)均由父窗口这里完成,
        // 系统不绘制任何 pressed/focus 视觉,彻底避免按下闪现系统按钮样式。
        WM_DRAWITEM => {
            let dis = lparam as *const DRAWITEMSTRUCT;
            if !dis.is_null() {
                let dis = &*dis;
                if dis.CtlType == ODT_BUTTON && dis.CtlID == ID_OPT_SAVE as u32 {
                    // ODS_SELECTED=按下;其余恢复 normal。focus 不额外描边,保持扁平外观。
                    let state = if dis.itemState & ODS_SELECTED != 0 { 2 } else { 0 };
                    draw_save_button(dis.hDC, dis.hwndItem, state);
                }
            }
            0
        }

        // 标签/说明文字绘制:白色背景融入面板,说明文字用灰色与主标签区分
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT => {
            let hdc = wparam as HDC;
            SetBkMode(hdc, TRANSPARENT as i32);
            let ctrl_id = GetDlgCtrlID(lparam as HWND);
            if msg == WM_CTLCOLORSTATIC
                && (ctrl_id == ID_OPT_VERSION as i32 || ctrl_id == ID_OPT_COPYRIGHT as i32)
            {
                SetTextColor(hdc, 0x00808080); // 版本号/版权灰色,与主标签区分
            } else {
                SetTextColor(hdc, 0x00000000); // 黑色主标签
            }
            GetStockObject(WHITE_BRUSH) as LRESULT
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        // 不 PostQuitMessage:主消息泵由托盘窗口的 WM_DESTROY 终止
        WM_DESTROY => {
            OPTIONS_OPEN.store(false, Ordering::Relaxed);
            OPTIONS_HWND.store(0, Ordering::Relaxed);
            HELP_PINNED.lock().take();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// 保存面板设置:校验延迟 → 写注册表并更新运行时值 → 同步自启动 → 关闭面板。
/// 任一环节失败弹错误框且不关闭,用户修正后可重试。
unsafe fn save_options(hwnd: HWND) {
    let edit = GetDlgItem(hwnd, ID_OPT_EDIT_DELAY as i32);
    let mut buf = [0u16; 32];
    let len = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
    let text = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    let ms = match parse_long_press_ms(&text) {
        Some(v) => v,
        None => {
            show_error(&tpl(
                tr().err_delay_range,
                &[&config::MIN_LONG_PRESS_MS, &config::MAX_LONG_PRESS_MS],
            ));
            return;
        }
    };
    let path = match config_path() {
        Some(p) => p,
        None => {
            show_error(tr().err_config_path);
            return;
        }
    };
    let exclude_text = {
        let edit2 = GetDlgItem(hwnd, ID_OPT_EDIT_EXCLUDE as i32);
        let mut buf = [0u16; 2048];
        let len = GetWindowTextW(edit2, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    };
    let exclude = config::parse_exclude_list(&exclude_text);
    // 语言下拉框:按 Lang::all() 顺序映射选中索引
    let combo = GetDlgItem(hwnd, ID_OPT_COMBO_LANGUAGE as i32);
    let sel = SendMessageW(combo, CB_GETCURSEL, 0, 0) as usize;
    let lang = Lang::all().get(sel).copied().unwrap_or(Lang::Zh);
    let admin_check = GetDlgItem(hwnd, ID_OPT_CHECK_RUN_AS_ADMIN as i32);
    let want_admin = SendMessageW(admin_check, BM_GETCHECK, 0, 0) != 0;
    let cfg = config::Config {
        long_press_ms: ms,
        exclude_processes: exclude.clone(),
        language: lang.code().to_string(),
        run_as_admin: want_admin,
    };
    if !config::save(&cfg, &path) {
        log::error("保存 config.toml 失败");
        show_error(tr().err_save_failed);
        return;
    }
    log::info(&format!(
        "保存设置: 延迟={ms}ms 排除={exclude:?} 语言={} 管理员={want_admin}",
        lang.code()
    ));
    *LONG_PRESS_MS.lock() = ms;
    *EXCLUDE_PROCESSES.lock() = exclude;
    *LANGUAGE.lock() = lang;
    update_tray_tooltip();
    let prev_admin = RUN_AS_ADMIN.load(Ordering::Relaxed);
    RUN_AS_ADMIN.store(want_admin, Ordering::Relaxed);

    // 开机启动(与管理员模式联动):
    // - 管理员模式:开机启动由计划任务承担,Run 键必须清除(防登录时双启动)
    // - 普通模式:按勾选框写入/删除 Run 键
    let check = GetDlgItem(hwnd, ID_OPT_CHECK_AUTOSTART as i32);
    let want_autostart = SendMessageW(check, BM_GETCHECK, 0, 0) != 0;
    let ok = if want_admin {
        if is_autostart_enabled() {
            reg_delete_value(HKEY_CURRENT_USER, AUTOSTART_KEY, AUTOSTART_VALUE_NAME)
        } else {
            true
        }
    } else {
        let need_write = want_autostart != is_autostart_enabled();
        !need_write
            || if want_autostart {
                reg_write_value(
                    HKEY_CURRENT_USER,
                    AUTOSTART_KEY,
                    AUTOSTART_VALUE_NAME,
                    &current_exe_quoted(),
                )
            } else {
                reg_delete_value(HKEY_CURRENT_USER, AUTOSTART_KEY, AUTOSTART_VALUE_NAME)
            }
    };
    if !ok {
        log::warn("保存开机自启动设置失败");
        show_error(tr().err_save_autostart);
        return;
    }

    // 管理员模式动作:开启(UAC 提权重启)或关闭(删任务 + 降权重启)
    if want_admin == prev_admin {
        // 状态未变化:仅刷新其他设置
        DestroyWindow(hwnd);
        return;
    }
    if want_admin {
        if is_elevated() {
            // 已提权:无需重启,静默确保任务存在
            if !scheduled_task_exists() && !create_scheduled_task() {
                log::warn("创建开机提权启动计划任务失败");
                show_error(tr().err_create_elevated_task);
            }
            DestroyWindow(hwnd);
            return;
        }
        // 未提权:关面板 → UAC 提权重启;取消则回滚配置并提示
        DestroyWindow(hwnd);
        if restart_elevated() {
            PostQuitMessage(0);
        } else {
            RUN_AS_ADMIN.store(false, Ordering::Relaxed);
            let rollback = config::Config {
                long_press_ms: *LONG_PRESS_MS.lock(),
                exclude_processes: EXCLUDE_PROCESSES.lock().clone(),
                language: LANGUAGE.lock().code().to_string(),
                run_as_admin: false,
            };
            config::save(&rollback, &path);
            log::info("用户取消 UAC,管理员模式回滚");
            show_error(tr().err_uac_cancelled);
        }
        return;
    }
    // 关闭管理员模式:删任务 → 降权重启
    DestroyWindow(hwnd);
    if is_elevated() {
        if scheduled_task_exists() && !delete_scheduled_task() {
            log::warn("删除开机提权启动计划任务失败");
            show_error(tr().err_delete_elevated_task);
        }
        if restart_unelevated() {
            PostQuitMessage(0);
        } else {
            // 降级:任务已删、配置已写 false,继续以管理员运行,提示手动重启
            show_error(tr().err_unelevate_failed);
        }
    } else if scheduled_task_exists() && !delete_scheduled_task() {
        // 未提权却残留任务(罕见):无权限删除,提示用户
        log::warn("未提权删除计划任务失败");
        show_error(tr().err_delete_elevated_task);
    }
}

/// 以消息框展示致命错误(先落日志:消息框可能无人值守或被遮挡)
fn show_error(message: &str) {
    log::error(&format!("[ui] 错误提示: {message}"));
    unsafe {
        let text = to_utf16(message);
        let title = to_utf16("CapIMESwitch");
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

// ---------- 键盘钩子 ----------

/// 最近一次非 CapsLock 按下的 vk(识别键盘自动重复导致的取消)
static LAST_OTHER_VK: AtomicU32 = AtomicU32::new(0);

/// 排除程序列表是否命中当前前景进程;列表为空时直接返回 false(不查窗口)。
/// 注意:本函数在低级键盘钩子回调内执行,返回前不能做文件 I/O。
fn is_excluded_process() -> bool {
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
fn foreground_exe_name() -> Option<String> {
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
unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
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
fn on_key_down(vk: u32) -> Option<Action> {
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

fn on_key_up(vk: u32) -> Option<Action> {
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
fn on_timer_tick() {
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
fn execute(action: Action) {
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

fn make_key_input(vk: u16, keyup: bool) -> INPUT {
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
fn send_inputs(label: &str, inputs: &[INPUT]) -> bool {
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
fn send_win_space() {
    let inputs = [
        make_key_input(VK_LWIN, false),
        make_key_input(VK_SPACE, false),
        make_key_input(VK_SPACE, true),
        make_key_input(VK_LWIN, true),
    ];
    send_inputs("Win+Space", &inputs);
}

/// 合成 CapsLock 按下+释放:切换大小写状态(LED 同步)
fn send_caps_toggle() -> bool {
    let inputs = [
        make_key_input(VK_CAPITAL, false),
        make_key_input(VK_CAPITAL, true),
    ];
    send_inputs("CapsLock", &inputs)
}

// ---------- 定时器 ----------

fn arm_timer() {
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

fn disarm_timer() {
    let mut armed = TIMER_ARMED.lock();
    if *armed {
        let hwnd = TRAY_HWND.load(Ordering::Relaxed) as HWND;
        unsafe {
            KillTimer(hwnd, CAPS_TIMER_ID);
        }
        *armed = false;
    }
}

// ---------- 看门狗(长时间运行问题取证) ----------

/// 每 30s 巡检一次:落盘钩子事件日志、修复卡死状态、检测 CapsLock 状态漂移、心跳。
fn watchdog_tick() {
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
fn log_heartbeat(now: u64) {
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
fn process_stats() -> (u32, u32, u32, usize, usize) {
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
fn start_watchdog_thread() {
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

// ---------- UTF-16 工具 ----------

/// &str → 以 NUL 结尾的 UTF-16 序列
fn to_utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 将字符串写入定长 UTF-16 数组(直到数组末尾或字符串结尾,末尾自动补 0)
fn set_utf16(dst: &mut [u16], s: &str) {
    let mut it = s.encode_utf16();
    for slot in dst.iter_mut() {
        *slot = match it.next() {
            Some(c) => c,
            None => break,
        };
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn ico_parses_target_image() {
        // 构建期 ICO 已知布局:6 条目 16/20/24/32/48/256,16px 为首(offset=102,len=1128)
        let (ptr, len) = ico_for_size(APP_ICON_BYTES, 16).expect("应能解析 ico");
        let off = unsafe { ptr.offset_from(APP_ICON_BYTES.as_ptr()) } as usize;
        assert_eq!(off, 102);
        assert_eq!(len, 1128);
        assert!(off + len as usize <= APP_ICON_BYTES.len());
    }

    #[test]
    fn ico_picks_nearest_size() {
        // 构造内存 ICO:16x16 在前,32x32 在后
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0, 2, 0]);
        let mut body_offsets = Vec::new();
        for &(w, body_len) in &[(16u32, 100usize), (32, 200)] {
            let entry = 6 + 16 * body_offsets.len();
            ico.push(w as u8);
            ico.push(w as u8);
            ico.extend_from_slice(&[0, 0]);
            ico.extend_from_slice(&1u16.to_le_bytes());
            ico.extend_from_slice(&32u16.to_le_bytes());
            ico.extend_from_slice(&(body_len as u32).to_le_bytes());
            ico.extend_from_slice(&((22 + entry) as u32).to_le_bytes());
            body_offsets.push(22 + entry);
        }
        ico.extend(std::iter::repeat_n(0u8, body_offsets[1] + 200));
        // 目标 16 → 命中 16x16
        let (ptr, len) = ico_for_size(&ico, 16).expect("应能解析");
        let off = unsafe { ptr.offset_from(ico.as_ptr()) } as usize;
        assert_eq!(off, body_offsets[0], "应选中 16x16");
        assert_eq!(len, 100);
        // 目标 32 → 命中 32x32
        let (ptr, len) = ico_for_size(&ico, 32).expect("应能解析");
        let off = unsafe { ptr.offset_from(ico.as_ptr()) } as usize;
        assert_eq!(off, body_offsets[1], "应选中 32x32");
        assert_eq!(len, 200);
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    use windows_sys::Win32::System::Registry::RegDeleteTreeW;

    /// 测试专用临时键(避免写真实 Run 键),测试结束删除。
    /// 每个测试用独立子键,防止并行执行时互相清理。
    const TEST_KEY_A: &str = r"Software\CapIMESwitch_Test_A";
    const TEST_KEY_B: &str = r"Software\CapIMESwitch_Test_B";

    fn cleanup(key: &str) {
        let key_w = to_utf16(key);
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, key_w.as_ptr());
        }
    }

    #[test]
    fn write_read_delete_roundtrip() {
        cleanup(TEST_KEY_A);
        // 初始不存在
        assert_eq!(reg_read_value(HKEY_CURRENT_USER, TEST_KEY_A, "v"), None);
        // 写入并读回
        assert!(reg_write_value(
            HKEY_CURRENT_USER,
            TEST_KEY_A,
            "v",
            r#""C:\Program Files\cap-ime-switch.exe""#
        ));
        assert_eq!(
            reg_read_value(HKEY_CURRENT_USER, TEST_KEY_A, "v").as_deref(),
            Some(r#""C:\Program Files\cap-ime-switch.exe""#)
        );
        // 覆盖写入
        assert!(reg_write_value(HKEY_CURRENT_USER, TEST_KEY_A, "v", "second"));
        assert_eq!(
            reg_read_value(HKEY_CURRENT_USER, TEST_KEY_A, "v").as_deref(),
            Some("second")
        );
        // 删除后不存在
        assert!(reg_delete_value(HKEY_CURRENT_USER, TEST_KEY_A, "v"));
        assert_eq!(reg_read_value(HKEY_CURRENT_USER, TEST_KEY_A, "v"), None);
        // 删除不存在的值也视为成功(幂等)
        assert!(reg_delete_value(HKEY_CURRENT_USER, TEST_KEY_A, "v"));
        cleanup(TEST_KEY_A);
    }

    #[test]
    fn unicode_value_roundtrip() {
        cleanup(TEST_KEY_B);
        assert!(reg_write_value(
            HKEY_CURRENT_USER,
            TEST_KEY_B,
            "v",
            "含中文\"路径\""
        ));
        assert_eq!(
            reg_read_value(HKEY_CURRENT_USER, TEST_KEY_B, "v").as_deref(),
            Some("含中文\"路径\"")
        );
        cleanup(TEST_KEY_B);
    }

    #[test]
    fn parse_long_press_ms_validation() {
        // 合法值:范围内且容忍首尾空白
        assert_eq!(parse_long_press_ms("500"), Some(500));
        assert_eq!(parse_long_press_ms(" 500 "), Some(500));
        assert_eq!(parse_long_press_ms("100"), Some(100), "下边界");
        assert_eq!(parse_long_press_ms("5000"), Some(5000), "上边界");
        // 非法值:越界 / 非数字 / 空 / 负数 / 小数
        assert_eq!(parse_long_press_ms("99"), None, "低于下边界");
        assert_eq!(parse_long_press_ms("5001"), None, "高于上边界");
        assert_eq!(parse_long_press_ms(""), None);
        assert_eq!(parse_long_press_ms("abc"), None);
        assert_eq!(parse_long_press_ms("-1"), None);
        assert_eq!(parse_long_press_ms("0"), None);
        assert_eq!(parse_long_press_ms("500.5"), None);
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
mod menu_icon_tests {
    use super::*;

    /// 读取 16x16 BGRA 位图中 (x,y) 处的像素
    fn px(bitmap: &[u8], x: usize, y: usize) -> (u8, u8, u8, u8) {
        let i = (y * 16 + x) * 4;
        (bitmap[i], bitmap[i + 1], bitmap[i + 2], bitmap[i + 3])
    }

    #[test]
    fn each_icon_bitmap_is_16x16_32bpp() {
        for kind in [
            MenuIcon::Language,
            MenuIcon::Autostart,
            MenuIcon::AutostartOn,
            MenuIcon::AutostartOff,
            MenuIcon::Options,
            MenuIcon::Exit,
            MenuIcon::Shield,
        ] {
            let px = draw_menu_icon_pixels(kind);
            assert_eq!(px.len(), 16 * 16 * 4, "{kind:?} 尺寸应为 16x16x4");
        }
    }

    #[test]
    fn autostart_on_green_off_red() {
        let on = draw_menu_icon_pixels(MenuIcon::AutostartOn);
        let off = draw_menu_icon_pixels(MenuIcon::AutostartOff);
        // 右侧圆环像素(避开顶部开口)
        let (b_on, g_on, r_on, a_on) = px(&on, 12, 8);
        let (b_off, g_off, r_off, a_off) = px(&off, 12, 8);
        assert!(a_on > 200, "启用电源圆环应不透明 alpha={a_on}");
        assert!(a_off > 200, "关闭电源圆环应不透明 alpha={a_off}");
        // 启用为绿调:绿通道最高
        assert!(
            g_on > r_on && g_on > b_on,
            "启用图标应为绿调 g={g_on} r={r_on} b={b_on}"
        );
        // 关闭为红调:红通道最高
        assert!(
            r_off > g_off && r_off > b_off,
            "关闭图标应为红调 r={r_off} g={g_off} b={b_off}"
        );
        // 两状态颜色必须可区分
        assert_ne!(
            (b_on, g_on, r_on),
            (b_off, g_off, r_off),
            "启停图标颜色应可区分"
        );
    }

    #[test]
    fn globe_center_is_opaque_blue_and_corners_transparent() {
        let bmp = draw_menu_icon_pixels(MenuIcon::Language);
        let (b, _g, r, a) = px(&bmp, 8, 8);
        assert!(a > 200, "地球中心应不透明, alpha={a}");
        assert!(b > 150 && b > r, "地球应为蓝色调 b={b} r={r}");
        for (x, y) in [(0, 0), (15, 0), (0, 15), (15, 15)] {
            let (_, _, _, a) = px(&bmp, x, y);
            assert_eq!(a, 0, "({x},{y}) 角应透明");
        }
    }

    #[test]
    fn power_icon_has_top_gap_and_vertical_bar() {
        let bmp = draw_menu_icon_pixels(MenuIcon::Autostart);
        // 顶部中心缺口处(圆环开口)应无像素
        let (_, _, _, a_gap) = px(&bmp, 8, 3);
        // 竖杆:顶部中心
        let (_, _, _, a_bar) = px(&bmp, 7, 4);
        assert!(a_gap < 60, "电源符号顶部应有开口 alpha={a_gap}");
        assert!(a_bar > 150, "电源竖杆应存在 alpha={a_bar}");
    }

    #[test]
    fn options_sliders_have_three_knobs() {
        let bmp = draw_menu_icon_pixels(MenuIcon::Options);
        for (x, y) in [(10, 4), (5, 8), (11, 11)] {
            let (_, _, _, a) = px(&bmp, x, y);
            assert!(a > 150, "滑块 ({x},{y}) 应不透明 alpha={a}");
        }
    }

    #[test]
    fn exit_x_has_crossing_strokes() {
        let bmp = draw_menu_icon_pixels(MenuIcon::Exit);
        let (_, _, _, a) = px(&bmp, 8, 8);
        assert!(a > 150, "X 中心应不透明 alpha={a}");
        let (_, _, _, a2) = px(&bmp, 7, 7);
        assert!(a2 > 100, "X 左上臂应存在 alpha={a2}");
    }

    #[test]
    fn clock_icon_has_ring_and_hands() {
        let bmp = draw_menu_icon_pixels(MenuIcon::Clock);
        let (_, _, _, a_ring) = px(&bmp, 8, 2);
        assert!(a_ring > 100, "钟面圆环应存在 alpha={a_ring}");
        let (_, _, _, a_min) = px(&bmp, 7, 4);
        assert!(a_min > 150, "分针(向上)应存在 alpha={a_min}");
        let (_, _, _, a_hour) = px(&bmp, 10, 7);
        assert!(a_hour > 150, "时针(向右)应存在 alpha={a_hour}");
    }

    #[test]
    fn blocked_icon_has_ring_and_slash() {
        let bmp = draw_menu_icon_pixels(MenuIcon::Blocked);
        let (_, _, _, a_ring) = px(&bmp, 8, 2);
        assert!(a_ring > 100, "禁止圆环应存在 alpha={a_ring}");
        let (_, _, _, a_slash) = px(&bmp, 7, 8);
        assert!(a_slash > 150, "禁止斜杠应存在 alpha={a_slash}");
    }

    #[test]
    fn menu_icon_pixels_are_premultiplied() {
        // 预乘不变式:任一颜色通道 <= alpha。直通 alpha 会违反(如 b=255,a=128),
        // 半透明像素被 Win32 菜单当预乘解读导致颜色溢出(26H1 表现为蓝图标红边)。
        for kind in [
            MenuIcon::Language,
            MenuIcon::Autostart,
            MenuIcon::AutostartOn,
            MenuIcon::AutostartOff,
            MenuIcon::Options,
            MenuIcon::Exit,
            MenuIcon::Clock,
            MenuIcon::Blocked,
            MenuIcon::Shield,
        ] {
            let bmp = draw_menu_icon_pixels(kind);
            for i in (0..bmp.len()).step_by(4) {
                let (b, g, r, a) = (bmp[i], bmp[i + 1], bmp[i + 2], bmp[i + 3]);
                assert!(
                    b <= a && g <= a && r <= a,
                    "{kind:?} 像素#{i} 未预乘: b={b} g={g} r={r} a={a}"
                );
            }
        }
        // 防退化:地球图标须真的含半透明像素(细线/高光),否则上述不变式空转
        let globe = draw_menu_icon_pixels(MenuIcon::Language);
        let has_semi = globe.chunks(4).any(|px| px[3] > 0 && px[3] < 255);
        assert!(has_semi, "地球图标应含半透明像素");
    }
}

// ===== 回归测试:托盘点击时选项面板置前(面板存在时点击托盘应抬升面板而非弹菜单) =====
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

// ===== 回归测试:选项面板加行后布局不越界、控件不重叠 =====
#[cfg(test)]
mod panel_layout_tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS;
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowLongW, GetWindowRect, GWL_STYLE, PM_REMOVE, PeekMessageW,
    };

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

    #[test]
    fn options_panel_layout_stays_in_bounds() {
        let _gate = TEST_WINDOW_LOCK.lock();
        unsafe {
            let hmod = GetModuleHandleW(std::ptr::null::<u16>());
            // 与 tray_raise_tests 并行运行时窗口类可能已被对方注册(类注册后进程内不注销)
            let class_ok =
                register_window_class(hmod) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
            assert!(class_ok, "注册托盘窗口类");
            let opt_class_ok =
                register_options_window_class(hmod) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
            assert!(opt_class_ok, "注册面板窗口类");
            let tray = create_hidden_window(hmod);
            open_options_panel(tray);
            let opt = FindWindowW(to_utf16(OPTIONS_WINDOW_CLASS).as_ptr(), std::ptr::null());
            assert!(!opt.is_null(), "选项面板应已创建");
            pump(200);

            // 客户区高度:版权文本底(348+16=364)不得越界
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(opt, &mut rc);
            assert!(rc.bottom > 364, "客户区高度不足: bottom={}", rc.bottom);

            // 新控件必须存在
            let admin_check = GetDlgItem(opt, ID_OPT_CHECK_RUN_AS_ADMIN as i32);
            assert_ne!(admin_check, std::ptr::null_mut(), "缺少管理员勾选框");
            assert_ne!(
                GetDlgItem(opt, ID_OPT_HELP_RUN_AS_ADMIN as i32),
                std::ptr::null_mut(),
                "缺少管理员帮助问号"
            );

            // 关键控件边界:客户区原点屏幕坐标 + 控件矩形,断言不超出客户区
            let mut origin: POINT = POINT { x: 0, y: 0 };
            ClientToScreen(opt, &mut origin);
            for (name, id) in [
                ("管理员勾选框", ID_OPT_CHECK_RUN_AS_ADMIN),
                ("保存按钮", ID_OPT_SAVE),
                ("版本号", ID_OPT_VERSION),
                ("版权", ID_OPT_COPYRIGHT),
                ("帮助栏", ID_OPT_HELP_BAR),
            ] {
                let c = GetDlgItem(opt, id as i32);
                assert_ne!(c, std::ptr::null_mut(), "{name} 控件缺失");
                let mut cr: RECT = std::mem::zeroed();
                GetWindowRect(c, &mut cr);
                assert!(
                    cr.left >= origin.x && cr.top >= origin.y,
                    "{name} 超出客户区左上: left={} top={} origin=({},{})",
                    cr.left,
                    cr.top,
                    origin.x,
                    origin.y
                );
                assert!(
                    cr.right <= origin.x + rc.right && cr.bottom <= origin.y + rc.bottom,
                    "{name} 超出客户区右下: right={} bottom={} client=({},{})",
                    cr.right,
                    cr.bottom,
                    origin.x + rc.right,
                    origin.y + rc.bottom
                );
            }

            // 管理员勾选框与"以管理员身份启动"标签不得重叠(标签右缘 < 勾选框左缘)
            let label_w = GetTextExtentPoint32W_label(opt);
            assert!(label_w > 0, "标签宽度测量失败");
            // 布局公式: label_x=38, help_x=38+max_label+4, right_x=help_x+16+12
            let right_x = 38 + label_w + 4 + 16 + 12;
            let mut ar: RECT = std::mem::zeroed();
            GetWindowRect(admin_check, &mut ar);
            assert!(
                origin.x + right_x <= ar.left,
                "标签/问号与勾选框重叠: right_x={} check_left={}",
                origin.x + right_x,
                ar.left
            );

            DestroyWindow(opt);
            DestroyWindow(tray);
        }
    }

    /// 测量"以管理员身份启动"标签像素宽度(与 create_options_controls 同一测量方式)
    unsafe fn GetTextExtentPoint32W_label(opt: HWND) -> i32 {
        let dc = GetDC(opt);
        let old_font = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        let s = tr().label_run_as_admin;
        let w = to_utf16(s);
        let mut size: SIZE = std::mem::zeroed();
        let ok = GetTextExtentPoint32W(
            dc,
            w.as_ptr(),
            s.encode_utf16().count() as i32,
            &mut size,
        );
        SelectObject(dc, old_font);
        ReleaseDC(opt, dc);
        if ok != 0 {
            size.cx
        } else {
            0
        }
    }

    /// 回归:compute_options_layout 必须保证输入列最小宽度(RU 超长标签不挤掉控件)
    #[test]
    fn layout_never_shrinks_input_below_min() {
        // 模拟客户区 424(440 外框);max_label 远超任何语言的实测宽度
        let lay = compute_options_layout(424, 10_000);
        assert!(
            lay.right_w >= PANEL_MIN_INPUT_W,
            "输入列宽 {} 应至少 PANEL_MIN_INPUT_W={}",
            lay.right_w,
            PANEL_MIN_INPUT_W
        );
        // 标签列被收缩,不再以原始超长宽度铺开
        assert!(lay.max_label < 10_000, "过宽标签应被收缩");
        // 客户区过窄(极端窄屏)时输入列不为负
        let narrow = compute_options_layout(120, 5_000);
        assert!(narrow.right_w >= 0, "窄屏输入列不应为负: {}", narrow.right_w);
    }

    /// 回归:俄语(mark_as_admin 标签极长)打开面板后输入控件仍在客户区内
    #[test]
    fn russian_panel_keeps_inputs_in_bounds() {
        let _gate = TEST_WINDOW_LOCK.lock();
        let prev_lang = *LANGUAGE.lock();
        *LANGUAGE.lock() = Lang::Ru;
        unsafe {
            let hmod = GetModuleHandleW(std::ptr::null::<u16>());
            let opt_class_ok = register_options_window_class(hmod)
                || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
            assert!(opt_class_ok, "注册面板窗口类");
            let tray = create_hidden_window(hmod);
            open_options_panel(tray);
            let opt = FindWindowW(to_utf16(OPTIONS_WINDOW_CLASS).as_ptr(), std::ptr::null());
            assert!(!opt.is_null(), "选项面板应已创建");
            pump(200);

            // 输入列最左控件(语言下拉框右侧),验证其右缘不超客户区右缘
            let mut origin: POINT = POINT { x: 0, y: 0 };
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(opt, &mut rc);
            ClientToScreen(opt, &mut origin);
            // 语言下拉框是唯一会随列宽自适应变化宽度的输入控件
            let combo = GetDlgItem(opt, ID_OPT_COMBO_LANGUAGE as i32);
            assert_ne!(combo, std::ptr::null_mut(), "语言下拉框缺失");
            let mut cr: RECT = std::mem::zeroed();
            GetWindowRect(combo, &mut cr);
            assert!(
                cr.right <= origin.x + rc.right,
                "俄语下拉框超出客户区右缘: right={} bound={}",
                cr.right,
                origin.x + rc.right
            );
            // 输入列保持足够宽(≥ 最小输入列宽),未被长标签挤掉
            assert!(
                cr.right - cr.left >= PANEL_MIN_INPUT_W,
                "俄语输入列过窄: 宽={} 期望 ≥ {}",
                cr.right - cr.left,
                PANEL_MIN_INPUT_W
            );

            DestroyWindow(opt);
            DestroyWindow(tray);
        }
        *LANGUAGE.lock() = prev_lang;
    }


    /// 回归:保存按钮必须为 BS_OWNERDRAW。按下视觉由父窗口 WM_DRAWITEM 统一绘制,
    /// 系统不再自绘 pressed/focus,否则按下/长按时会闪现系统标准按钮样式。
    #[test]
    fn save_button_is_owner_draw() {
        let _gate = TEST_WINDOW_LOCK.lock();
        unsafe {
            let hmod = GetModuleHandleW(std::ptr::null::<u16>());
            let opt_class_ok = register_options_window_class(hmod)
                || GetLastError() == ERROR_CLASS_ALREADY_EXISTS;
            assert!(opt_class_ok, "注册面板窗口类");
            let tray = create_hidden_window(hmod);
            open_options_panel(tray);
            let opt = FindWindowW(to_utf16(OPTIONS_WINDOW_CLASS).as_ptr(), std::ptr::null());
            assert!(!opt.is_null(), "选项面板应已创建");
            pump(100);

            let save = GetDlgItem(opt, ID_OPT_SAVE as i32);
            assert_ne!(save, std::ptr::null_mut(), "保存按钮缺失");
            // GWL_STYLE 低比特为 BS_* 类型:BS_OWNERDRAW=11(0x0000000B)
            let style = GetWindowLongW(save, GWL_STYLE) as u32;
            assert_eq!(
                style & 0x0F,
                BS_OWNERDRAW as u32,
                "保存按钮应为 BS_OWNERDRAW, 实际 style=0x{style:08X}"
            );

            // 触发一次 WM_DRAWITEM:父窗口 options_wnd_proc 必须消费自绘(返回 0),
            // 且不得抛出(模拟按下态 ODS_SELECTED)
            let mut dis: DRAWITEMSTRUCT = std::mem::zeroed();
            dis.CtlType = ODT_BUTTON;
            dis.CtlID = ID_OPT_SAVE as u32;
            dis.hwndItem = save;
            dis.itemState = ODS_SELECTED;
            let hdc = GetDC(opt);
            assert!(!hdc.is_null(), "获取面板 DC");
            dis.hDC = hdc;
            dis.rcItem = RECT {
                left: 0,
                top: 0,
                right: 80,
                bottom: 28,
            };
            let ret = SendMessageW(opt, WM_DRAWITEM, 0, &dis as *const DRAWITEMSTRUCT as LPARAM);
            ReleaseDC(opt, hdc);
            assert_eq!(ret, 0, "父窗口应消费 WM_DRAWITEM 自绘");

            DestroyWindow(opt);
            DestroyWindow(tray);
        }
    }


}
