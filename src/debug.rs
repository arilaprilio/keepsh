use std::{
    backtrace::Backtrace,
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::Instant,
};

use log::{debug, info, LevelFilter};

use crate::config::{app_config_dir, app_data_dir, APPLICATION_ID, APPLICATION_TITLE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DebugLevel {
    Off,
    Debug,
    Trace,
}

static DEBUG_LEVEL: OnceLock<DebugLevel> = OnceLock::new();
static START_TIME: OnceLock<Instant> = OnceLock::new();
static LOG_FILE: OnceLock<Option<Mutex<File>>> = OnceLock::new();

pub fn parse_debug_value(raw: &str) -> DebugLevel {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "false" | "off" | "no" => DebugLevel::Off,
        "2" | "trace" | "verbose" | "all" => DebugLevel::Trace,
        _ => DebugLevel::Debug,
    }
}

fn detect_debug_level() -> DebugLevel {
    if let Ok(val) = std::env::var("DEBUG") {
        return parse_debug_value(&val);
    }
    if let Ok(val) = std::env::var("KEEPSH_DEBUG") {
        return parse_debug_value(&val);
    }
    DebugLevel::Off
}

pub fn level() -> DebugLevel {
    *DEBUG_LEVEL.get().unwrap_or(&DebugLevel::Off)
}

pub fn is_enabled() -> bool {
    level() >= DebugLevel::Debug
}

pub fn is_trace() -> bool {
    level() >= DebugLevel::Trace
}

fn open_optional_log_file() -> Option<Mutex<File>> {
    let raw = std::env::var("DEBUG_LOG").ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    match OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(file) => Some(Mutex::new(file)),
        Err(err) => {
            eprintln!(
                "[keepsh:debug] Failed to open DEBUG_LOG '{}': {}",
                path.display(),
                err
            );
            None
        }
    }
}

fn write_log_file_line(line: &str) {
    if let Some(Some(mutex)) = LOG_FILE.get() {
        if let Ok(mut file) = mutex.lock() {
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
        }
    }
}

fn install_panic_hook() {
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let elapsed = START_TIME
            .get()
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("unnamed");
        let location = panic_info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".to_string());
        let payload = if let Some(s) = panic_info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = panic_info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_string()
        };
        let bt = Backtrace::force_capture();
        let report = format!(
            "[+{:08.3}s] [PANIC] [thread:{}] at {}: {}\nBacktrace:\n{}\n",
            elapsed, thread_name, location, payload, bt
        );
        eprint!("{}", report);
        write_log_file_line(&report);
        prev_hook(panic_info);
    }));
}

pub fn init() -> DebugLevel {
    let start = *START_TIME.get_or_init(Instant::now);
    let detected = *DEBUG_LEVEL.get_or_init(detect_debug_level);

    if detected != DebugLevel::Off {
        if std::env::var_os("RUST_BACKTRACE").is_none() {
            std::env::set_var("RUST_BACKTRACE", "1");
        }
        let _ = LOG_FILE.get_or_init(open_optional_log_file);
        install_panic_hook();
    }

    let mut builder = env_logger::Builder::new();
    match detected {
        DebugLevel::Off => {
            if let Ok(rust_log) = std::env::var("RUST_LOG") {
                builder.parse_filters(&rust_log);
            } else {
                builder.filter_level(LevelFilter::Error);
            }
        }
        DebugLevel::Debug => {
            builder
                .filter_level(LevelFilter::Warn)
                .filter_module("keepsh", LevelFilter::Debug);
            if let Ok(rust_log) = std::env::var("RUST_LOG") {
                builder.parse_filters(&rust_log);
            }
        }
        DebugLevel::Trace => {
            builder
                .filter_level(LevelFilter::Debug)
                .filter_module("keepsh", LevelFilter::Trace);
            if let Ok(rust_log) = std::env::var("RUST_LOG") {
                builder.parse_filters(&rust_log);
            }
        }
    }

    if detected != DebugLevel::Off {
        builder.format(move |buf, record| {
            let elapsed = start.elapsed().as_secs_f64();
            let thread = std::thread::current();
            let thread_label = thread.name().unwrap_or("worker");
            let line = format!(
                "[+{:08.3}s] [{:<5}] [{}] [{}] {}\n",
                elapsed,
                record.level(),
                thread_label,
                record.target(),
                record.args()
            );
            write_log_file_line(&line);
            buf.write_all(line.as_bytes())
        });
    }

    let _ = builder.try_init();
    detected
}

pub fn log_startup_diagnostics(wsl_overrides: &[&str]) {
    if !is_enabled() {
        return;
    }

    info!(
        "{} v{} ({}) debug mode active (level={:?}, pid={})",
        APPLICATION_TITLE,
        env!("CARGO_PKG_VERSION"),
        APPLICATION_ID,
        level(),
        std::process::id()
    );
    info!(
        "Runtime: os={} arch={} wsl={:?} wsl_overrides={:?}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::var("WSL_DISTRO_NAME").ok(),
        wsl_overrides
    );
    info!(
        "Display env: GDK_BACKEND={:?} GSK_RENDERER={:?} DISPLAY={:?} WAYLAND_DISPLAY={:?}",
        std::env::var("GDK_BACKEND").ok(),
        std::env::var("GSK_RENDERER").ok(),
        std::env::var("DISPLAY").ok(),
        std::env::var("WAYLAND_DISPLAY").ok()
    );
    info!(
        "Paths: config_dir={:?} data_dir={:?} ssh_agent_present={}",
        app_config_dir(),
        app_data_dir(),
        std::env::var_os("SSH_AUTH_SOCK").is_some()
    );
    if let Ok(log_path) = std::env::var("DEBUG_LOG") {
        if !log_path.trim().is_empty() {
            debug!("Mirroring debug logs to file: {}", log_path.trim());
        }
    }
    debug!("Sensitive fields (passwords, passphrases, keystrokes, clipboard) are redacted");
}

pub fn log_toolkit_diagnostics() {
    if !is_enabled() {
        return;
    }

    info!(
        "GTK/Adw versions: GTK {}.{}.{}, Libadwaita {}.{}.{}",
        gtk4::major_version(),
        gtk4::minor_version(),
        gtk4::micro_version(),
        libadwaita::major_version(),
        libadwaita::minor_version(),
        libadwaita::micro_version(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_debug_env_values() {
        assert_eq!(parse_debug_value(""), DebugLevel::Off);
        assert_eq!(parse_debug_value("0"), DebugLevel::Off);
        assert_eq!(parse_debug_value("false"), DebugLevel::Off);
        assert_eq!(parse_debug_value("off"), DebugLevel::Off);
        assert_eq!(parse_debug_value("no"), DebugLevel::Off);

        assert_eq!(parse_debug_value("1"), DebugLevel::Debug);
        assert_eq!(parse_debug_value("true"), DebugLevel::Debug);
        assert_eq!(parse_debug_value("debug"), DebugLevel::Debug);

        assert_eq!(parse_debug_value("2"), DebugLevel::Trace);
        assert_eq!(parse_debug_value("trace"), DebugLevel::Trace);
        assert_eq!(parse_debug_value("verbose"), DebugLevel::Trace);
    }
}
