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

fn main() -> eframe::Result<()> {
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
            .with_title("BoltDM — Rust Native Download Manager")
            .with_icon(std::sync::Arc::new(build_viewport_icon()))
            .with_inner_size([1140.0, 720.0])
            .with_min_inner_size([880.0, 560.0]),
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
