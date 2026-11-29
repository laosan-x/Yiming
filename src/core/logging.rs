//! 统一日志层：stderr 镜像 + 单文件落盘 + 全局 panic hook。
//!
//! 之前项目里日志分散在三处：release 版 `eprintln!`（无处可看）、`nn.log`
//! （%LOCALAPPDATA%）、`dpi_debug.log` / `icon_debug.log`（exe 目录——admin
//! 安装到 Program Files 后标准用户不可写，静默失败）。本模块把所有路径
//! 收敛到一个文件：
//!
//! ```text
//! %LOCALAPPDATA%\yiming\cocole-iced\data\logs\app.log
//! ```
//! （directories 在 Windows 下 data_local_dir 自带 `data` 段，与 nn.log 同目录）
//!
//! 规则：
//! - **info / warn / error** 永远写文件（release 报障的唯一现场）；
//! - **debug** 只在 debug 构建写文件，release 直接丢弃（perf 之类的热点路径）；
//! - stderr 在 debug 构建始终输出，release 由 `windows_subsystem` 吞掉，无副作用；
//! - 超过 1MB 滚动为 `app.log.old`（保留上一份，防止单点截断丢现场）；
//! - 所有写失败静默忽略——日志层绝不能成为新的故障点。
//!
//! 用户报障流程：设置页「导出诊断包」（后续接入）或直接发送 app.log。

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::sync::{Mutex, OnceLock};

/// 单文件上限（1MB，与原 nn.log 同阈值）
const MAX_LOG_BYTES: u64 = 1_048_576;

static SINK: OnceLock<Option<Mutex<File>>> = OnceLock::new();

/// 惰性打开日志文件；目录不可写 / 磁盘故障时返回 None，调用方静默跳过。
fn sink() -> &'static Option<Mutex<File>> {
    SINK.get_or_init(|| {
        let dir = directories::ProjectDirs::from("cn", "yiming", "cocole-iced")
            .map(|d| d.data_local_dir().join("logs"))?;
        if std::fs::create_dir_all(&dir).is_err() {
            return None;
        }
        let path = dir.join("app.log");
        // 滚动：超过 1MB 改名为 .old（覆盖旧的 .old），下次启动重建新文件。
        // 注：句柄打开期间改名不影响本次写入，滚动在下次启动时生效——
        // 日志量低（本次会话远不到 1MB），这是简单且无 inode 陷阱的方案。
        if let Ok(meta) = std::fs::metadata(&path) {
            if meta.len() > MAX_LOG_BYTES {
                let old = dir.join("app.log.old");
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::rename(&path, &old);
            }
        }
        OpenOptions::new().create(true).append(true).open(&path).ok().map(Mutex::new)
    })
}

/// Unix 秒时间戳（与原 nn.log 格式一致，避免引入 chrono 运行时依赖）
fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn debug(msg: &str) {
    if cfg!(debug_assertions) {
        write("DEBUG", msg);
    }
}

pub fn info(msg: &str) {
    write("INFO", msg);
}

pub fn warn(msg: &str) {
    write("WARN", msg);
}

pub fn error(msg: &str) {
    write("ERROR", msg);
}

fn write(level: &str, msg: &str) {
    // stderr：debug 构建始终可见；release 版被 windows_subsystem 吞掉，
    // 但 CLI 子命令（--dump-mask / probe）和测试仍能看到
    eprintln!("[{level}] {msg}");
    if let Some(file) = sink() {
        let line = format!("[{}] [{level}] {msg}\n", unix_secs());
        if let Ok(mut f) = file.lock() {
            let _ = f.write_all(line.as_bytes());
            // 每条 flush：日志量低（单会话通常 <1MB），但保证崩溃/强杀前
            // 最后现场不丢——报障价值最高的就是这几行。
            let _ = f.flush();
        }
    }
}

/// 安装全局 panic hook：panic 现场（位置 + 消息 + 线程）写入 app.log 后
/// 再交给默认 hook（stderr / IDE 控制台）。解决此前「后台线程 panic 被
/// `spawn_blocking(...).ok()` 吞成笼统的『读取线程异常退出』，现场全丢」。
pub fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".into());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".into()
        };
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("<unnamed>").to_string();
        write(
            "PANIC",
            &format!(
                "v{} 线程「{name}」{}: {payload}",
                crate::version::APP_VERSION,
                loc
            ),
        );
        default_hook(info);
    }));
}

/* ═════════════════ 调用侧宏 ═════════════════ */

#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => { $crate::core::logging::debug(&format!($($arg)*)) };
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => { $crate::core::logging::info(&format!($($arg)*)) };
}

#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => { $crate::core::logging::warn(&format!($($arg)*)) };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => { $crate::core::logging::error(&format!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 日志目录必须可定位且 app.log 可写（失败会让全部诊断能力失效）
    #[test]
    fn sink_is_writable() {
        let Some(file) = sink() else {
            panic!("日志目录不可创建/打开（%LOCALAPPDATA% 环境异常）");
        };
        let mut f = file.lock().unwrap();
        f.write_all(b"").unwrap(); // append 模式写空串，验证句柄有效
    }

    /// 各级别调用不得 panic（文件被杀毒软件锁住等场景）
    #[test]
    fn all_levels_are_panic_free() {
        debug("test debug");
        info("test info");
        warn("test warn");
        error("test error");
    }
}
