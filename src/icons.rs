//! 应用图标:构建期 ICO 解析、托盘/菜单/面板自绘图标与 GDI 位图缓存。

use crate::*;

/// 从 ICO 中挑选与目标尺寸最接近的原生图像条目,使其能被"原样"给定或最小缩放。
/// 保证托盘/窗口在当前 DPI 下命中精确像素尺寸,避免 shell 缩放引入模糊与色偏。
pub(crate) fn ico_for_size(data: &[u8], target: u32) -> Option<(*const u8, u32)> {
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
pub(crate) fn load_app_icon() -> Option<HICON> {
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
pub(crate) fn icon_from_resource(target: u32) -> Option<HICON> {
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

// ---------- 托盘菜单图标 ----------

/// 菜单图标尺寸(像素)
pub(crate) const MENU_ICON_SIZE: i32 = 16;
/// 图标主色(品牌蓝,与 build.rs 图标一致)
pub(crate) const ICON_BLUE: [f32; 3] = [0.13, 0.55, 1.0];
/// 地球经纬线亮色
pub(crate) const ICON_LIGHT: [f32; 3] = [0.70, 0.86, 1.0];
/// 开机启动启用色(绿)
pub(crate) const ICON_ON: [f32; 3] = [0.20, 0.75, 0.35];
/// 开机启动禁用色(红)
pub(crate) const ICON_OFF: [f32; 3] = [0.85, 0.28, 0.25];

/// 托盘菜单/选项面板图标种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuIcon {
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
pub(crate) struct Rgba {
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
pub(crate) fn dist_pt(x: f32, y: f32, px: f32, py: f32) -> f32 {
    ((x - px) * (x - px) + (y - py) * (y - py)).sqrt()
}

/// 点到线段 (x1,y1)-(x2,y2) 的距离
pub(crate) fn dist_seg(x: f32, y: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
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
pub(crate) fn cover(d: f32, half: f32) -> f32 {
    (half + 0.5 - d).clamp(0.0, 1.0)
}

/// 实心圆
pub(crate) fn fill_circle(p: &mut Rgba, x: f32, y: f32, cx: f32, cy: f32, r: f32, color: [f32; 3]) {
    let a = cover(dist_pt(x, y, cx, cy), r);
    if a > 0.0 {
        p.over(color[0], color[1], color[2], a);
    }
}

/// 线段
pub(crate) fn fill_line(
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
pub(crate) fn draw_globe(p: &mut Rgba, x: f32, y: f32) {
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
pub(crate) fn draw_power_color(p: &mut Rgba, x: f32, y: f32, color: [f32; 3]) {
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
pub(crate) fn draw_power(p: &mut Rgba, x: f32, y: f32) {
    draw_power_color(p, x, y, ICON_BLUE);
}

/// 绘制滑杆:三条轨道 + 三个圆形滑块
pub(crate) fn draw_sliders(p: &mut Rgba, x: f32, y: f32) {
    for ty in [4.5, 8.0, 11.5] {
        fill_line(p, x, y, 3.0, ty, 13.0, ty, 0.4, ICON_BLUE);
    }
    fill_circle(p, x, y, 10.5, 4.5, 1.9, ICON_BLUE);
    fill_circle(p, x, y, 5.5, 8.0, 1.9, ICON_BLUE);
    fill_circle(p, x, y, 11.5, 11.5, 1.9, ICON_BLUE);
}

/// 绘制 X:两条对角粗线
pub(crate) fn draw_exit(p: &mut Rgba, x: f32, y: f32) {
    fill_line(p, x, y, 4.0, 4.0, 12.0, 12.0, 0.9, ICON_BLUE);
    fill_line(p, x, y, 12.0, 4.0, 4.0, 12.0, 0.9, ICON_BLUE);
}

/// 绘制时钟:圆环 + 向上分针 + 向右时针
pub(crate) fn draw_clock(p: &mut Rgba, x: f32, y: f32) {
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
pub(crate) fn draw_blocked(p: &mut Rgba, x: f32, y: f32) {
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
pub(crate) fn draw_shield(p: &mut Rgba, x: f32, y: f32) {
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
pub(crate) fn menu_icon_pixel(kind: MenuIcon, x: f32, y: f32) -> (u8, u8, u8, u8) {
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
pub(crate) fn draw_menu_icon_pixels(kind: MenuIcon) -> Vec<u8> {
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
pub(crate) static MENU_ICON_BITMAPS: Mutex<[usize; 9]> = Mutex::new([0; 9]);

/// 惰性创建并缓存指定菜单图标位图
pub(crate) fn menu_icon_bitmap(kind: MenuIcon) -> HBITMAP {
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
pub(crate) unsafe fn create_menu_icon_bitmap(kind: MenuIcon) -> HBITMAP {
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
pub(crate) fn destroy_menu_icon_bitmaps() {
    let mut cache = MENU_ICON_BITMAPS.lock();
    for slot in cache.iter_mut() {
        if *slot != 0 {
            unsafe { DeleteObject(*slot as HBITMAP) };
            *slot = 0;
        }
    }
}

/// 选项面板标签图标 HICON 缓存(按 MenuIcon 顺序索引,0 = 未创建)
pub(crate) static PANEL_ICON_ICONS: Mutex<[usize; 9]> = Mutex::new([0; 9]);

/// 惰性创建并缓存面板标签图标 HICON
pub(crate) fn panel_icon_hicon(kind: MenuIcon) -> HICON {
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
pub(crate) unsafe fn create_panel_icon(kind: MenuIcon) -> HICON {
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
pub(crate) fn destroy_panel_icons() {
    let mut cache = PANEL_ICON_ICONS.lock();
    for slot in cache.iter_mut() {
        if *slot != 0 {
            unsafe { DestroyIcon(*slot as HICON) };
            *slot = 0;
        }
    }
}

/// 给菜单项设置左侧图标(MIIM_BITMAP,图标槽独立于勾选标记)
pub(crate) unsafe fn set_menu_item_icon(menu: HMENU, cmd: usize, hbmp: HBITMAP) {
    if hbmp.is_null() {
        return;
    }
    let mut mii: MENUITEMINFOW = std::mem::zeroed();
    mii.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
    mii.fMask = MIIM_BITMAP;
    mii.hbmpItem = hbmp;
    SetMenuItemInfoW(menu, cmd as u32, 0, &mii);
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
