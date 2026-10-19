//! 选项面板:控件创建、布局、自绘保存按钮与设置保存。

use crate::*;
use crate::{
    autostart::*, icons::*, reg::*, tray::update_tray_tooltip, util::*,
};

// ---------- 选项面板 ----------

/// 注册选项面板窗口类(独立 WndProc 处理面板消息)
pub(crate) unsafe fn register_options_window_class(hmod: *mut core::ffi::c_void) -> bool {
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
pub(crate) unsafe fn open_options_panel(owner: HWND) {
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
pub(crate) unsafe fn set_control_font(hwnd: HWND) {
    let font = GetStockObject(DEFAULT_GUI_FONT);
    SendMessageW(hwnd, WM_SETFONT, font as usize as WPARAM, 1 as LPARAM);
}

/// 创建问号帮助图标(16x16 "?" 文本居中,不依赖图标 API,任何环境必然可见)
pub(crate) unsafe fn create_help_icon(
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
pub(crate) unsafe fn create_label_icon(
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
pub(crate) unsafe fn show_help_bar(parent: HWND, ctrl_id: usize) {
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
pub(crate) unsafe fn hide_help_bar(parent: HWND) {
    let bar = GetDlgItem(parent, ID_OPT_HELP_BAR as i32);
    ShowWindow(bar, SW_HIDE);
}

/// 点击问号:固定显示对应说明,再次点击(或点击其他问号)时切换隐藏
pub(crate) unsafe fn on_help_icon_click(parent: HWND, ctrl_id: usize) {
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
pub(crate) unsafe fn subclass_help_icon(help: HWND) {
    if ORIG_STATIC_PROC.load(Ordering::Relaxed) == 0 {
        let cls = GetClassLongPtrW(help, GCLP_WNDPROC) as usize;
        ORIG_STATIC_PROC.store(cls, Ordering::Relaxed);
    }
    SetWindowLongPtrW(help, GWLP_WNDPROC, help_icon_subproc as *const () as isize);
}

/// 问号图标子类化窗口过程
pub(crate) unsafe extern "system" fn help_icon_subproc(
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
pub(crate) unsafe fn draw_save_button(hdc: HDC, hwnd: HWND, state: u8) {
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
pub(crate) const PANEL_MIN_INPUT_W: i32 = 200;
/// 面板外框相对于客户区的额外宽度(左右边框之和)。
pub(crate) const PANEL_NONCLIENT_W: i32 = 16;
/// 面板外框最小宽度(保持既有紧凑尺寸)。
pub(crate) const PANEL_MIN_W: i32 = 440;

/// 测量当前语言下最宽标签的像素宽度(与实际控件相同字体/DPI,
/// GetDC(NULL) 取主屏 DC——面板按主屏居中,DPI 一致)。
/// 全部测量失败时回退固定宽度 130。
pub(crate) unsafe fn measure_max_label_width() -> i32 {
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
pub(crate) struct OptionsLayout {
    max_label: i32,
    help_x: i32,
    right_x: i32,
    right_w: i32,
}

/// 依据客户区宽与最宽标签像素宽计算面板横向布局。
/// 输入列必须保住 PANEL_MIN_INPUT_W:过长的标签(俄语等)会被收缩到
/// 输入列最小宽之前的余量,绝不把输入控件挤出面板右缘。
pub(crate) fn compute_options_layout(client_w: i32, max_label_in: i32) -> OptionsLayout {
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
pub(crate) unsafe fn create_options_controls(parent: HWND, hmod: *mut core::ffi::c_void) {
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
pub(crate) unsafe extern "system" fn options_wnd_proc(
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
pub(crate) unsafe fn save_options(hwnd: HWND) {
    let edit = GetDlgItem(hwnd, ID_OPT_EDIT_DELAY as i32);
    let mut buf = [0u16; 32];
    let len = GetWindowTextW(edit, buf.as_mut_ptr(), buf.len() as i32);
    let text = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    let ms = match config::parse_long_press_ms(&text) {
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

/// 选项面板已存在时将其置前(必要时先还原最小化),防止被其他窗口覆盖。
/// 托盘点击时调用,替代面板打开期间被屏蔽的菜单弹出,避免误以为托盘点击无效。
///
/// SetForegroundWindow 受前台锁限制,后台进程调用可能被系统拒绝(点击托盘时
/// 由 shell 授予权限,通常成功);先以 topmost 闪烁强制面板回到 z 序最顶层兜底,
/// 再尝试激活抢焦点。
pub(crate) unsafe fn bring_options_to_front() {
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
            let label_w = get_text_extent_label(opt);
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
    unsafe fn get_text_extent_label(opt: HWND) -> i32 {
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
