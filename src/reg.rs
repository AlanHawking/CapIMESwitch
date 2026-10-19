//! 注册表读写(REG_SZ / REG_DWORD),参数化以便单测。

use crate::*;
use crate::util::*;

// ---------- 注册表通用读写(参数化,便于测试) ----------

/// 读取 REG_SZ 值,不存在或非 REG_SZ 返回 None
pub(crate) fn reg_read_value(root: HKEY, subkey: &str, name: &str) -> Option<String> {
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
pub(crate) fn reg_write_value(root: HKEY, subkey: &str, name: &str, value: &str) -> bool {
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
pub(crate) fn reg_delete_value(root: HKEY, subkey: &str, name: &str) -> bool {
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

/// 读取 REG_DWORD(HKCU\Control Panel\Desktop\LowLevelHooksTimeout 等)
pub(crate) fn reg_read_dword(root: HKEY, subkey: &str, name: &str) -> Option<u32> {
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

}
