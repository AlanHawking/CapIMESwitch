//! 运行期诊断日志。
//!
//! 目的:为「运行数小时后静默退出」「托盘还在但 CapsLock 失效」这类只在长时间运行
//! 后出现的故障留下可追溯证据。设计要点:
//! - 普通线程直接追加写文件;键盘钩子线程只把整行日志塞进有界队列,由看门狗定时器
//!   落盘——低级键盘钩子回调有系统超时限制(LowLevelHooksTimeout),回调内禁止文件 I/O。
//! - 单文件上限 2MB,超出后轮转为 `<name>.1`(只保留一份),不清空历史。
//! - exe 目录不可写(例如装到 Program Files)时回退 `%LOCALAPPDATA%\CapIMESwitch`,
//!   再回退临时目录;全部失败则日志静默禁用。
//! - 启动时解析上一会话日志尾部,判断上次是正常退出还是异常消失。

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

/// 日志文件名(exe 同目录)
pub const LOG_NAME: &str = "cap-ime-switch.log";
/// 单文件上限,超过后轮转
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
/// 钩子线程缓冲队列上限;溢出计数并在下次落盘时提示
const DEFERRED_CAP: usize = 256;
/// 读取日志尾部字节数(用于判断上一会话如何结束)
const TAIL_BYTES: u64 = 32 * 1024;

static PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
static FILE_LOCK: Mutex<()> = Mutex::new(());
static DEFERRED: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// 初始化日志路径,返回最终使用的文件。可重复调用(以最后一次为准,主要供测试)。
pub fn init(exe_dir: &Path) -> PathBuf {
    let primary = exe_dir.join(LOG_NAME);
    let path = if writable(&primary) {
        primary
    } else {
        fallback_path().filter(|p| writable(p)).unwrap_or(primary)
    };
    *PATH.lock() = Some(path.clone());
    path
}

/// 当前日志路径(未初始化返回 None)
pub fn path() -> Option<PathBuf> {
    PATH.lock().clone()
}

/// 记录一条 INFO
pub fn info(msg: &str) {
    write_line("INFO ", msg);
}

/// 记录一条 WARN(异常但可继续)
pub fn warn(msg: &str) {
    write_line("WARN ", msg);
}

/// 记录一条 ERROR
pub fn error(msg: &str) {
    write_line("ERROR", msg);
}

fn write_line(level: &str, msg: &str) {
    let line = format!("{} [{}] [{}] {}", timestamp(), tid(), level, msg);
    write_raw(&line);
}

fn write_raw(line: &str) {
    let Some(path) = path() else { return };
    let _guard = FILE_LOCK.lock();
    rotate_if_needed(&path);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

/// 崩溃路径专用:尽力写一行,拿不到锁就放弃(绝不能在崩溃处理里死等)。
pub fn crash(msg: &str) {
    let Some(path) = PATH.try_lock().and_then(|p| p.clone()) else {
        return;
    };
    let Some(_guard) = FILE_LOCK.try_lock() else {
        return;
    };
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} [{}] [FATAL] {}", timestamp(), tid(), msg);
    }
}

/// 钩子线程调用:只入队,不触碰文件。时间戳在事件发生时生成,保留真实顺序。
pub fn defer_info(msg: String) {
    defer("INFO ", msg);
}

/// 钩子线程调用:只入队,不触碰文件
pub fn defer_warn(msg: String) {
    defer("WARN ", msg);
}

fn defer(level: &str, msg: String) {
    let line = format!("{} [{}] [{}] {}", timestamp(), tid(), level, msg);
    let mut q = DEFERRED.lock();
    if q.len() < DEFERRED_CAP {
        q.push_back(line);
    } else {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// 把缓冲队列写入文件,返回写入条数。由看门狗/后台线程周期调用。
pub fn flush_deferred() -> usize {
    let batch: Vec<String> = {
        let mut q = DEFERRED.lock();
        q.drain(..).collect()
    };
    let dropped = DROPPED.swap(0, Ordering::Relaxed);
    if dropped > 0 {
        warn(&format!("[log] 缓冲队列已满,丢弃 {dropped} 条钩子事件日志"));
    }
    if batch.is_empty() {
        return 0;
    }
    let Some(path) = path() else { return 0 };
    let _guard = FILE_LOCK.lock();
    rotate_if_needed(&path);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        for line in &batch {
            let _ = writeln!(f, "{line}");
        }
    }
    batch.len()
}

fn writable(path: &Path) -> bool {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .is_ok()
}

fn fallback_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("CapIMESwitch");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(LOG_NAME))
}

/// 轮转后的备份路径(与主日志同目录)
fn rotated_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.1", path.display()))
}

/// 超过上限则把当前日志改名为 `.1`(保留一份历史)
fn rotate_if_needed(path: &Path) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    if meta.len() < MAX_LOG_BYTES {
        return;
    }
    let backup = rotated_path(path);
    let _ = std::fs::remove_file(&backup);
    let _ = std::fs::rename(path, &backup);
}

/// 上一会话摘要
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviousSession {
    /// 最后一条 `[hb]` 心跳行的时间戳
    pub last_heartbeat: Option<String>,
    /// 最后一条 `[exit] clean` 行的时间戳
    pub last_exit: Option<String>,
    /// 正常退出原因(日志中 `reason=` 之后的内容)
    pub exit_reason: Option<String>,
    /// 最后一条非空日志行(用于判断上次是否以退出标记收尾、以及最后活动时间)
    pub last_line: Option<String>,
}

impl PreviousSession {
    /// 上次是否正常收尾:最后一条日志必须是 `[exit] clean`。
    /// 只要日志还有后续内容(心跳/事件/错误),就说明进程没走到正常退出打印。
    pub fn clean(&self) -> bool {
        self.last_line
            .as_deref()
            .is_some_and(|line| line.contains("[exit] clean"))
    }

    /// 最后活动时间(最后一条日志行的时间戳)
    pub fn last_activity(&self) -> Option<String> {
        self.last_line.as_deref().map(timestamp_of)
    }

    /// 供启动日志展示的一行摘要
    pub fn summary(&self) -> String {
        let hb = self.last_heartbeat.as_deref().unwrap_or("无");
        let activity = self.last_activity().unwrap_or_else(|| "无".to_string());
        let reason = self.exit_reason.as_deref().unwrap_or("无");
        if self.clean() {
            format!("上次运行正常退出: 最后活动={activity} 原因={reason}")
        } else {
            format!(
                "上次运行未记录正常退出(可能崩溃/被结束/系统关机): 最后活动={activity} 最后心跳={hb}"
            )
        }
    }
}

/// 读取上一会话摘要;首次运行或历史不可读时返回 None
pub fn previous_session() -> Option<PreviousSession> {
    let path = path()?;
    if let Some(prev) = parse_file(&path) {
        return Some(prev);
    }
    // 刚轮转过且新日志还没有心跳/退出标记时,历史在 .1
    parse_file(&rotated_path(&path))
}

fn parse_file(path: &Path) -> Option<PreviousSession> {
    let text = read_tail(path)?;
    let mut last_heartbeat = None;
    let mut last_exit = None;
    let mut exit_reason = None;
    let mut last_line = None;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        last_line = Some(line.to_string());
        if line.contains("[hb] ") {
            last_heartbeat = Some(timestamp_of(line));
        } else if line.contains("[exit] clean") {
            last_exit = Some(timestamp_of(line));
            exit_reason = line
                .find("reason=")
                .map(|i| line[i + "reason=".len()..].trim().to_string());
        }
    }
    last_line.as_ref()?;
    Some(PreviousSession {
        last_heartbeat,
        last_exit,
        exit_reason,
        last_line,
    })
}

fn read_tail(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        // 从行中间开始读时丢弃第一段残缺行
        Some(text.split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default())
    } else {
        Some(text)
    }
}

/// 日志行时间戳固定为前 23 个字符: `YYYY-MM-DD HH:MM:SS.mmm`
fn timestamp_of(line: &str) -> String {
    line.chars().take(23).collect()
}

fn timestamp() -> String {
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
        )
    }
}

fn tid() -> u32 {
    unsafe { GetCurrentThreadId() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "capimeswitch-log-{}-{:?}-{tag}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn clean_exit_requires_marker_after_heartbeat() {
        let dir = temp_dir("clean");
        let path = dir.join(LOG_NAME);
        std::fs::write(
            &path,
            "2026-10-20 10:00:00.000 [1] [INFO ] [hb] uptime=60s\r\n\
             2026-10-20 10:05:00.000 [1] [INFO ] [hb] uptime=360s\r\n\
             2026-10-20 10:06:00.000 [1] [INFO ] [exit] clean reason=托盘菜单退出\r\n",
        )
        .expect("写日志");
        let prev = parse_file(&path).expect("应解析出上一会话");
        assert!(prev.clean(), "退出标记晚于最后心跳应判定正常退出");
        assert_eq!(prev.exit_reason.as_deref(), Some("托盘菜单退出"));
        assert!(prev.summary().contains("正常退出"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_exit_marker_is_abnormal() {
        let dir = temp_dir("abnormal");
        let path = dir.join(LOG_NAME);
        std::fs::write(
            &path,
            "2026-10-20 10:00:00.000 [1] [INFO ] [hb] uptime=60s\r\n\
             2026-10-20 12:00:00.000 [1] [INFO ] [hb] uptime=7260s\r\n",
        )
        .expect("写日志");
        let prev = parse_file(&path).expect("应解析出上一会话");
        assert!(!prev.clean());
        assert_eq!(prev.last_heartbeat.as_deref(), Some("2026-10-20 12:00:00.000"));
        assert!(prev.summary().contains("未记录正常退出"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deferred_lines_flush_to_file() {
        let dir = temp_dir("deferred");
        init(&dir);
        defer_info("hook probe 测试行".to_string());
        let flushed = flush_deferred();
        assert!(flushed >= 1, "应至少写出一条缓冲日志");
        let text = std::fs::read_to_string(dir.join(LOG_NAME)).expect("读取日志");
        assert!(text.contains("hook probe 测试行"), "缓冲日志应落盘: {text}");
        assert!(text.contains("[INFO ]"), "应带级别标记");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn startup_only_log_is_abnormal() {
        let dir = temp_dir("startup-only");
        let path = dir.join(LOG_NAME);
        std::fs::write(
            &path,
            "2026-10-20 10:00:00.000 [1] [INFO ] 键盘钩子安装成功,进入消息循环\r\n",
        )
        .expect("写日志");
        let prev = parse_file(&path).expect("有内容就应有上一会话摘要");
        assert!(!prev.clean(), "没有退出标记应判定异常消失");
        assert_eq!(prev.last_activity().as_deref(), Some("2026-10-20 10:00:00.000"));
        assert_eq!(prev.last_heartbeat, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rotation_moves_current_file_aside() {
        let dir = temp_dir("rotate");
        let path = dir.join(LOG_NAME);
        std::fs::write(&path, vec![b'x'; (MAX_LOG_BYTES + 1) as usize]).expect("写大文件");
        rotate_if_needed(&path);
        assert!(!path.exists(), "超过上限后主日志应被移走");
        assert!(rotated_path(&path).exists(), "应生成 .1 备份");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tail_read_drops_partial_first_line() {
        let dir = temp_dir("tail");
        let path = dir.join(LOG_NAME);
        let mut content = String::from("HEAD-PARTIAL\n");
        content.push_str(&"x".repeat(TAIL_BYTES as usize));
        content.push_str("\nTAIL-LAST\n");
        std::fs::write(&path, content).expect("写日志");
        let tail = read_tail(&path).expect("应读取尾部");
        assert!(!tail.contains("HEAD-PARTIAL"), "起始残缺行应被丢弃");
        assert!(tail.contains("TAIL-LAST"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
