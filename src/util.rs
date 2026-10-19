//! 通用工具:UTF-16 转换、exe 同目录路径、错误提示框。

use crate::*;

/// 配置文件路径:exe 所在目录下的 config.toml(portable,安装目录用户可写)
pub(crate) fn config_path() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|p| p.join("config.toml"))
}

/// 以消息框展示致命错误(先落日志:消息框可能无人值守或被遮挡)
pub(crate) fn show_error(message: &str) {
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

// ---------- UTF-16 工具 ----------

/// &str → 以 NUL 结尾的 UTF-16 序列
pub(crate) fn to_utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 将字符串写入定长 UTF-16 数组(直到数组末尾或字符串结尾,末尾自动补 0)
pub(crate) fn set_utf16(dst: &mut [u16], s: &str) {
    let mut it = s.encode_utf16();
    for slot in dst.iter_mut() {
        *slot = match it.next() {
            Some(c) => c,
            None => break,
        };
    }
}
