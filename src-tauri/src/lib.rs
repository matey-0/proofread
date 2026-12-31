pub mod analysis;
pub mod commands;
pub mod diff;
pub mod eval;
pub mod feedback;
pub mod lint;
pub mod llm;
pub mod offsets;
pub mod settings;
pub mod window_state;

use std::sync::{Arc, Mutex};
use tauri::{LogicalSize, Manager, WindowEvent};

pub fn run() {
    run_with_initial_file(None);
}

pub fn run_with_initial_file(initial_file_text: Option<String>) {
    let last_bounds: Arc<Mutex<Option<window_state::WindowBounds>>> = Arc::new(Mutex::new(None));
    let bounds_for_events = Arc::clone(&last_bounds);

    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::LlmRuns::default())
        .manage(commands::AnalysisRuns::default())
        .manage(llm::chunk::ChunkCache::default())
        .manage(commands::InitialFileText::from_option(initial_file_text))
        .setup(move |app| {
            if let Some(window) = app.get_webview_window("main")
                && let Ok(dir) = settings::config_dir()
                && let Some(saved) = window_state::load_window_bounds(&dir)
            {
                let (max_w, max_h) = window
                    .current_monitor()
                    .ok()
                    .flatten()
                    .map(|monitor| {
                        let scale = monitor.scale_factor().max(0.5);
                        let size = monitor.size();
                        (
                            Some(f64::from(size.width) / scale),
                            Some(f64::from(size.height) / scale),
                        )
                    })
                    .unwrap_or((None, None));
                let clamped = window_state::clamp_window_bounds(saved, max_w, max_h);
                let _ = window.set_size(LogicalSize::new(clamped.width, clamped.height));
                if let Ok(mut slot) = last_bounds.lock() {
                    *slot = Some(clamped);
                }
            }
            Ok(())
        })
        .on_window_event(move |window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::Resized(physical) => {
                    if physical.width == 0 || physical.height == 0 {
                        return;
                    }
                    if window.is_maximized().unwrap_or(false)
                        || window.is_minimized().unwrap_or(false)
                    {
                        return;
                    }
                    let scale = window.scale_factor().unwrap_or(1.0).max(0.5);
                    let logical = window_state::WindowBounds {
                        width: f64::from(physical.width) / scale,
                        height: f64::from(physical.height) / scale,
                    };
                    if let Ok(mut slot) = bounds_for_events.lock() {
                        *slot = Some(logical);
                    }
                }
                WindowEvent::CloseRequested { .. } => {
                    if let Ok(slot) = bounds_for_events.lock()
                        && let Some(bounds) = *slot
                        && let Ok(dir) = settings::config_dir()
                    {
                        let _ = window_state::save_window_bounds(&dir, bounds);
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::load_config,
            commands::load_settings,
            commands::save_settings,
            commands::lint,
            commands::list_models,
            commands::test_decision_model,
            commands::test_languagetool,
            commands::get_vale_status,
            commands::run_vale_sync,
            commands::read_dropped_text_file,
            commands::take_initial_file_text,
            commands::analyze_text,
            commands::cancel_analysis,
            commands::run_style_analysis,
            commands::run_readability_analysis,
            commands::run_repetition_analysis,
            commands::run_explanation,
            commands::start_proofread,
            commands::stop_proofread,
            commands::write_export_file,
            commands::load_dictionary,
            commands::add_to_dictionary,
            commands::remove_from_dictionary,
            commands::log_feedback,
            commands::get_feedback_log_status,
            commands::delete_feedback_log,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
pub(crate) fn test_temp_dir(name: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let dir = std::env::temp_dir().join(format!(
        "proofread-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test temp dir");
    dir
}
