pub mod analysis;
pub mod commands;
pub mod diff;
pub mod lint;
pub mod llm;
pub mod offsets;
pub mod presets;
pub mod settings;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::LlmRuns::default())
        .manage(commands::AnalysisRuns::default())
        .invoke_handler(tauri::generate_handler![
            commands::load_config,
            commands::load_settings,
            commands::save_settings,
            commands::load_preset,
            commands::save_preset,
            commands::save_preset_as,
            commands::rename_preset,
            commands::delete_preset,
            commands::list_presets,
            commands::lint,
            commands::list_models,
            commands::test_decision_model,
            commands::analyze_text,
            commands::cancel_analysis,
            commands::run_style_analysis,
            commands::run_readability_analysis,
            commands::run_repetition_analysis,
            commands::run_explanation,
            commands::start_proofread,
            commands::stop_proofread,
            commands::basic_proofread,
            commands::write_export_file,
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
