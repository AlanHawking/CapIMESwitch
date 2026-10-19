//! 系统托盘图标与右键菜单。

use crate::*;
use crate::{autostart::*, diag::*, icons::*, util::*};

/// 添加系统托盘图标
pub(crate) unsafe fn add_tray_icon(hwnd: HWND) -> bool {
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
pub(crate) unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

/// 托盘右键菜单:开机启动(带勾选标记)+ 选项 + 语言子菜单 + 退出
pub(crate) unsafe fn show_tray_menu(hwnd: HWND) {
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

/// 刷新托盘 tooltip(语言切换后即时生效)
pub(crate) unsafe fn update_tray_tooltip() {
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
