use lapce_core::directory::Directory;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{filter::Targets, reload::Handle};

use crate::tracing::*;

#[inline(always)]
pub(crate) fn logging() -> (Handle<Targets>, Option<WorkerGuard>) {
    use tracing_subscriber::{filter, fmt, prelude::*, reload};

    let (log_file, guard) = match Directory::logs_directory()
        .and_then(|dir| {
            tracing_appender::rolling::Builder::new()
                .max_log_files(10)
                .rotation(tracing_appender::rolling::Rotation::DAILY)
                .filename_prefix("lapce")
                .filename_suffix("log")
                .build(dir)
                .ok()
        })
        .map(tracing_appender::non_blocking)
    {
        Some((log_file, guard)) => (Some(log_file), Some(guard)),
        None => (None, None),
    };

    let (log_file_filter, reload_handle) =
        reload::Subscriber::new(log_file_targets());

    let console_filter_targets = std::env::var("LAPCE_LOG")
        .unwrap_or_default()
        .parse::<filter::Targets>()
        .unwrap_or_default();

    let registry = tracing_subscriber::registry();
    if let Some(log_file) = log_file {
        let file_layer = tracing_subscriber::fmt::subscriber()
            .with_ansi(false)
            .with_writer(log_file)
            .with_filter(log_file_filter);
        registry
            .with(file_layer)
            .with(
                fmt::Subscriber::default()
                    .with_line_number(true)
                    .with_target(true)
                    .with_thread_names(true)
                    .with_filter(console_filter_targets),
            )
            .init();
    } else {
        registry
            .with(fmt::Subscriber::default().with_filter(console_filter_targets))
            .init();
    };

    (reload_handle, guard)
}

/// What goes into the log file.
pub(crate) fn log_file_targets() -> Targets {
    Targets::new()
        .with_target("lapce_app", LevelFilter::DEBUG)
        .with_target("lapce_proxy", LevelFilter::DEBUG)
        .with_target("lapce_core", LevelFilter::DEBUG)
        // One line for each call of a plugin, at INFO.
        .with_target("wasmtime", LevelFilter::WARN)
        .with_target("wiggle", LevelFilter::WARN)
        // Where the ones without a value are.
        .with_target("tracing::span", LevelFilter::WARN)
        .with_default(LevelFilter::from_level(TraceLevel::INFO))
}

#[cfg(windows)]
pub(super) fn error_modal(title: &str, msg: &str) -> i32 {
    use std::{ffi::OsStr, iter::once, mem, os::windows::prelude::OsStrExt};

    use windows::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_SYSTEMMODAL, MessageBoxW,
    };

    let result: i32;

    let title = OsStr::new(title)
        .encode_wide()
        .chain(once(0u16))
        .collect::<Vec<u16>>();
    let msg = OsStr::new(msg)
        .encode_wide()
        .chain(once(0u16))
        .collect::<Vec<u16>>();
    unsafe {
        result = MessageBoxW(
            mem::zeroed(),
            msg.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR | MB_SYSTEMMODAL,
        );
    }

    result
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn error_notification(title: &str, msg: &str) {
    use std::process::Stdio;

    use lapce_core::process::Start as _;

    // A notification's body is markup.
    let msg = msg
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let _ = std::process::Command::new("notify-send")
        .args([
            "-a",
            "dev.lapce.lapce",
            "-i",
            "dev.lapce.lapce",
            "-c",
            "error",
            "-u",
            "critical",
            "--",
            title,
            &msg,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .start();
}

#[cfg(test)]
mod tests {
    use super::log_file_targets;
    use crate::tracing::TraceLevel;

    #[test]
    fn the_log_file_has_no_line_for_each_call_of_a_plugin() {
        let targets = log_file_targets();
        for target in [
            "tracing::span",
            "wasmtime_wasi::p1",
            "wasmtime_wasi::p0",
            "wiggle",
            "wasmtime",
        ] {
            assert!(!targets.would_enable(target, &TraceLevel::INFO), "{target}");
            assert!(targets.would_enable(target, &TraceLevel::WARN), "{target}");
        }
        assert!(
            targets.would_enable("lapce_proxy::plugin::wasi", &TraceLevel::DEBUG)
        );
        assert!(targets.would_enable("floem", &TraceLevel::INFO));
    }
}
