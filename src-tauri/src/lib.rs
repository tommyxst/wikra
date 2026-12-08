#[cfg(windows)]
mod capture_commands;
#[cfg(windows)]
pub mod clipper;
#[cfg(windows)]
mod credential_commands;
#[cfg(windows)]
mod desktop_commands;
pub mod dto;
#[cfg(windows)]
mod hotkeys;
#[cfg(windows)]
mod m2_commands;
#[cfg(windows)]
pub mod mcp;
mod memory;
mod model;
mod platform;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
pub mod storage;
#[cfg(windows)]
mod vault_config;
#[cfg(windows)]
mod wikra_commands;
#[cfg(windows)]
mod workspace;

pub fn run() {
    #[cfg(windows)]
    let silent_launch = std::env::args().skip(1).any(|arg| {
        let low = arg.trim().to_ascii_lowercase();
        low.starts_with("wikra://") && low.contains("silent=1")
    });
    #[cfg(windows)]
    let Some(instance_guard) =
        platform::SingleInstanceGuard::acquire_or_wake_existing(silent_launch)
    else {
        return;
    };
    #[cfg(windows)]
    let instance_wake_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(windows)]
    let instance_wake_thread: std::sync::Arc<
        std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    > = std::sync::Arc::new(std::sync::Mutex::new(None));
    #[cfg(windows)]
    let instance_guard = std::sync::Arc::new(instance_guard);

    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = {
        let wake_stop = instance_wake_stop.clone();
        let wake_guard = instance_guard.clone();
        let wake_slot = instance_wake_thread.clone();
        builder
            .plugin(tauri_plugin_dialog::init())
            .manage(std::sync::Mutex::new(
                capture_commands::WorkspaceState::default(),
            ))
            .manage(capture_commands::DesktopWindows::default())
            .manage(clipper::ClipperState::default())
            .on_window_event(capture_commands::on_window_event)
            .setup(move |app| {
                use tauri::Manager;
                if silent_launch && let Some(main_win) = app.get_webview_window("main") {
                    let _ = main_win.hide();
                }
                capture_commands::init_tray(app.handle())?;
                hotkeys::init(app.handle());
                m2_commands::init_organize_worker(app.handle());
                wikra_commands::init_buffer_worker(app.handle())?;
                clipper::init(app.handle());
                let wake_app = app.handle().clone();
                if let Some(handle) = wake_guard.spawn_wake_listener(wake_stop, move || {
                    if !capture_commands::capture_is_active(&wake_app) {
                        let _ = capture_commands::show_workbench_window(&wake_app);
                    }
                }) && let Ok(mut slot) = wake_slot.lock()
                {
                    *slot = Some(handle);
                }
                Ok(())
            })
    };
    #[cfg(windows)]
    let builder = builder.invoke_handler(tauri::generate_handler![
        capture_commands::open_workspace,
        capture_commands::init_standard_vault,
        capture_commands::update_workspace_dirs,
        capture_commands::resume_workspace,
        capture_commands::show_capture_window,
        capture_commands::load_capture_workspace,
        capture_commands::close_capture_window,
        capture_commands::list_recent_captures,
        capture_commands::search_records,
        capture_commands::rebuild_search_index,
        capture_commands::open_record_source,
        capture_commands::persist_draft,
        capture_commands::commit_capture,
        capture_commands::commit_capture_v2,
        capture_commands::confirm_capture,
        desktop_commands::pick_workspace_folder,
        desktop_commands::desktop_window_action,
        desktop_commands::is_main_maximized,
        desktop_commands::open_workspace_file,
        desktop_commands::open_external_url,
        desktop_commands::pick_workspace_markdown,
        desktop_commands::list_workspace_markdown_files,
        desktop_commands::read_workspace_image,
        credential_commands::set_credential,
        m2_commands::get_model_config,
        m2_commands::get_integrations_config,
        m2_commands::save_model_config,
        m2_commands::save_memory_config,
        m2_commands::test_model_connection,
        m2_commands::list_remote_models,
        m2_commands::test_memory_connection,
        m2_commands::list_notes,
        m2_commands::get_note_detail,
        m2_commands::update_note,
        m2_commands::trigger_note_organize,
        m2_commands::retry_memory_sync,
        m2_commands::drawer_counts,
        m2_commands::list_conflicts,
        m2_commands::create_conflict,
        m2_commands::resolve_conflict,
        m2_commands::list_wiki_documents,
        m2_commands::wiki_targets,
        m2_commands::map_wiki_target,
        m2_commands::unmap_wiki_target,
        m2_commands::create_wiki_target,
        m2_commands::list_wiki_suggestions,
        m2_commands::create_wiki_suggestion,
        m2_commands::apply_wiki_suggestion,
        m2_commands::recompare_wiki_suggestion,
        m2_commands::reject_wiki_suggestion,
        m2_commands::undo_wiki_suggestion,
        m2_commands::list_tasks,
        m2_commands::toggle_task,
        m2_commands::list_conversations,
        m2_commands::get_conversation,
        m2_commands::delete_conversation,
        m2_commands::send_chat_message,
        m2_commands::read_memory_item,
        settings::get_app_settings,
        settings::save_app_settings,
        wikra_commands::get_vault_config,
        wikra_commands::scan_vault_mapping,
        wikra_commands::save_vault_config,
        wikra_commands::preview_vault_metadata,
        wikra_commands::apply_vault_metadata,
        wikra_commands::list_library_tree,
        wikra_commands::get_wikra_overview,
        wikra_commands::read_document_detail,
        wikra_commands::save_markdown_document,
        wikra_commands::create_markdown_document,
        wikra_commands::append_human_understanding,
        wikra_commands::list_inbox_items,
        wikra_commands::get_inbox_item,
        wikra_commands::ingest_inbox_input,
        wikra_commands::complete_inbox_stub,
        wikra_commands::toggle_inbox_paragraph,
        wikra_commands::compile_inbox_item,
        wikra_commands::reorganize_raw_document,
        wikra_commands::promote_raw_to_wiki,
        wikra_commands::list_organize_overview,
        wikra_commands::cancel_buffer_item,
        wikra_commands::flush_buffer_now,
        wikra_commands::get_changeset_detail,
        wikra_commands::decide_review,
        wikra_commands::revert_changeset,
        wikra_commands::run_structure_lint,
        wikra_commands::apply_lint_fix,
        wikra_commands::undismiss_suggestion,
        wikra_commands::preview_semantic_lint,
        wikra_commands::run_semantic_lint,
        wikra_commands::escalate_lint_to_conflict,
        capture_commands::list_wikilink_candidates,
        wikra_commands::resolve_wikilink,
        wikra_commands::read_citation_context,
        wikra_commands::get_agent_integration,
        wikra_commands::set_mcp_raw_allow,
        wikra_commands::export_vault_skill,
        wikra_commands::test_mcp_stdio,
        wikra_commands::dismiss_suggestion,
        wikra_commands::teachback_turn,
        wikra_commands::save_answer_to_wiki,
        wikra_commands::global_search,
        hotkeys::get_hotkey,
        hotkeys::set_hotkey,
        clipper::get_clipper_status,
        clipper::update_clipper_settings,
        clipper::register_wikra_protocol_cmd,
        clipper::unregister_wikra_protocol_cmd,
        clipper::copy_clipper_token,
        clipper::reset_clipper_token,
        clipper::get_pending_clipper_pair,
        clipper::decide_clipper_pairing,
        clipper::take_pending_clip_open,
        clipper::open_extension_folder,
    ]);

    builder
        .build(tauri::generate_context!())
        .expect("desktop startup failed")
        .run(move |app, event| {
            #[cfg(windows)]
            match event {
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::Destroyed,
                    ..
                } if label == "main" => {
                    clipper::mark_main_window_destroyed(app);
                }
                tauri::RunEvent::ExitRequested {
                    code: None, api, ..
                } => api.prevent_exit(),
                tauri::RunEvent::Exit => {
                    instance_wake_stop.store(true, std::sync::atomic::Ordering::SeqCst);
                    if let Ok(mut slot) = instance_wake_thread.lock()
                        && let Some(handle) = slot.take()
                    {
                        let _ = handle.join();
                    }
                    let _ = &instance_guard;
                    clipper::shutdown(app);
                    wikra_commands::stop_buffer_worker(app);
                    hotkeys::shutdown(app);
                }
                _ => {}
            }
            #[cfg(not(windows))]
            let _ = (app, event);
        });
}
