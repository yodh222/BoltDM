#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod theme;
mod tray;
mod views;
mod widgets;

use app::BoltDmApp;
use boltdm_core::{build_http_client, DownloadManager};
use tracing_subscriber::EnvFilter;
use tray::build_viewport_icon;

#[cfg(windows)]
struct InstanceGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for InstanceGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Keeps one BoltDM process per desktop session. A later launch restores the
/// first window instead of starting a second download engine and tray icon.
#[cfg(windows)]
fn acquire_single_instance() -> Option<InstanceGuard> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let mutex_name: Vec<u16> = "Local\\BoltDM.SingleInstance"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        let title: Vec<u16> = "BoltDM — Fast File Downloader"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let window = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        if !window.is_null() {
            unsafe {
                ShowWindow(window, SW_RESTORE);
                SetForegroundWindow(window);
            }
        }
        unsafe {
            CloseHandle(handle);
        }
        return None;
    }
    Some(InstanceGuard(handle))
}

fn main() -> eframe::Result<()> {
    #[cfg(windows)]
    let Some(_instance_guard) = acquire_single_instance() else {
        return Ok(());
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    // Dedicated multi-threaded Tokio runtime for high-throughput async I/O & localhost IPC.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("boltdm-worker")
        .build()
        .expect("Failed to initialize Tokio runtime");

    let client = build_http_client().expect("Failed to construct HTTP client");
    let manager = {
        let _guard = rt.enter();
        DownloadManager::new(client)
    };
    let rt_handle = rt.handle().clone();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("BoltDM — Fast File Downloader")
            .with_icon(std::sync::Arc::new(build_viewport_icon()))
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "BoltDM",
        native_options,
        Box::new(move |cc| {
            // Wake UI only when engine publishes a snapshot -> 0% idle CPU.
            let ctx_wake = cc.egui_ctx.clone();
            manager.set_on_update_callback(move || {
                ctx_wake.request_repaint();
            });
            Ok(Box::new(BoltDmApp::new(cc, manager, rt_handle)))
        }),
    )
}
