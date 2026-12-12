//! Kroner Host - bootstrap only.
//!
//! Everything the host does lives in the `kernel/` modules: dock, bus,
//! plugin host, layout/session persistence, logging, process registry and
//! the app lifecycle itself. This file only wires them together and starts
//! the window.

mod kernel;
mod process_monitor;

use eframe::egui;
use kroner_ui_kit as ui_kit;

fn main() -> eframe::Result<()> {
    let logging = kernel::logging::init_logging();

    // Panic hook: every panic (with backtrace) also lands in the log file and
    // the Logs panel before the process dies.
    let default_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("PANIC: {info}");
        tracing::error!("Backtrace:\n{}", std::backtrace::Backtrace::force_capture());
        default_panic(info);
    }));

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        pid = std::process::id(),
        "Host starting"
    );
    tracing::info!(exe = ?std::env::current_exe(), "Host exe");
    tracing::info!(cwd = ?std::env::current_dir(), "Working directory");
    tracing::info!(log_file = %logging.log_path.display(), "Writing detailed logs here (RUST_LOG env var overrides verbosity, e.g. RUST_LOG=trace)");

    // Swagger UI for the plugin API docs (http://127.0.0.1:7741/docs/api).
    kernel::docs_server::spawn();

    let log_rx = logging.ui_rx.clone();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Kroner Host")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Kroner Host",
        options,
        Box::new(move |cc| {
            // Log which GPU / OpenGL driver the window actually runs on.
            if let Some(gl) = &cc.gl {
                use eframe::glow::HasContext;
                let (vendor, renderer, version) = unsafe {
                    (
                        gl.get_parameter_string(eframe::glow::VENDOR),
                        gl.get_parameter_string(eframe::glow::RENDERER),
                        gl.get_parameter_string(eframe::glow::VERSION),
                    )
                };
                tracing::info!(vendor = %vendor, renderer = %renderer, version = %version, "OpenGL context (GPU used by the UI)");
            } else {
                tracing::warn!("No OpenGL context available to query the GPU");
            }
            ui_kit::apply_theme(&cc.egui_ctx);
            let dock_style = ui_kit::dock_style(&cc.egui_ctx.style());
            kernel::HostApp::spawn_ui_watchdog(cc.egui_ctx.clone());
            tracing::info!("Watchdog thread started (detects OS-level main-thread stalls)");
            Ok(Box::new(kernel::HostApp::new(log_rx, dock_style)))
        }),
    );
    match &result {
        Ok(()) => tracing::info!("Host exiting normally"),
        Err(e) => tracing::error!(error = ?e, "Host exiting with error"),
    }
    // Keep the tracing file guard alive until here so the tail of the log is flushed.
    drop(logging);
    result
}
