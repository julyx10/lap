// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

/**
 * Main entry point for the Tauri application.
 * project: Lap
 * author:  julyx10
 * date:    2024-08-08
 */
#[cfg(target_os = "macos")]
use tauri::Emitter;
use tauri::Manager;
use tauri_plugin_aptabase::EventTracker;

mod metadata;
mod t_ai;
mod t_ai_png;
mod t_batch_rename;
mod t_cluster;
mod t_cmds;
mod t_common;
mod t_config;
mod t_dedup;
mod t_drag;
mod t_embedded_jpeg;
mod t_face;
mod t_guard;
mod t_heif;
mod t_http;
mod t_affinity;
mod t_image;
mod t_image_edits;
mod t_dng_preview;
mod t_af_area;
mod t_jpeg;
mod t_jxl;
mod t_lens;
mod t_libraw;
mod t_log;
mod t_raw_display;
mod t_menu;
mod t_migration;
mod t_montage;
mod t_tags;
#[cfg(target_os = "linux")]
mod t_touchpad_pinch;
mod t_motion_photo;
mod t_pasteboard;
mod t_protocol;
mod t_similar;
mod t_sqlite;
mod t_storage;
mod t_cache_storage;
mod t_startup;
mod t_utils;
mod t_video;

/// The main function is the entry point for the Tauri application.
#[tokio::main]
async fn main() {
    let context = tauri::generate_context!();
    t_config::set_app_identifier(&context.config().identifier);
    t_log::init();

    let startup = t_startup::StartupState::default();
    let builder = tauri::Builder::default();
    let builder = t_protocol::register_protocols(builder);

    let aptabase_enabled = option_env!("APTABASE_KEY")
        .filter(|k| !k.is_empty())
        .is_some();

    let builder = match option_env!("APTABASE_KEY").filter(|k| !k.is_empty()) {
        Some(key) => builder.plugin(tauri_plugin_aptabase::Builder::new(key).build()),
        None => builder,
    };

    let window_state_flags = tauri_plugin_window_state::StateFlags::all()
        & !tauri_plugin_window_state::StateFlags::VISIBLE;
    // Windows preview fullscreen is temporary and is owned by the frontend.
    // Restoring it here can leave the window in fullscreen state at startup.
    #[cfg(target_os = "windows")]
    let window_state_flags =
        window_state_flags & !tauri_plugin_window_state::StateFlags::FULLSCREEN;

    #[cfg(target_os = "windows")]
    let builder = builder.plugin(
        tauri::plugin::Builder::<_, ()>::new("fullscreen-client-area")
            .on_window_ready(|window| {
                if matches!(window.label(), "main" | "imageviewer" | "standalone-viewer") {
                    if let Err(error) = window.hwnd().map_err(std::io::Error::other)
                        .and_then(windows_fullscreen::install)
                    {
                        eprintln!("Failed to install fullscreen client area handler: {error}");
                    }
                }
            })
            .build(),
    );

    // WebKitGTK zooms the whole page on a touchpad pinch; route it to the
    // viewer's own zoom instead (see t_touchpad_pinch.rs).
    #[cfg(target_os = "linux")]
    let builder = builder.plugin(t_touchpad_pinch::plugin());

    let standalone_launch_path = std::env::args()
        .skip(1)
        .find_map(|arg| resolve_standalone_launch_arg(&arg));
    let is_standalone_launch = standalone_launch_path.is_some();

    let run_result = builder
        .plugin(
            tauri_plugin_window_state::Builder::default()
                // Let the frontend show the window after its first themed render.
                .with_state_flags(window_state_flags)
                .with_denylist(&["standalone-viewer"])
                .build(),
        )
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(startup)
        .manage(t_cmds::StandaloneLaunchState(std::sync::Mutex::new(
            standalone_launch_path.clone(),
        )))
        .manage(t_video::VideoManager::default())
        .manage(t_ai::AiState(std::sync::Mutex::new(t_ai::AiEngine::new())))
        .manage(t_face::FaceState(std::sync::Arc::new(
            std::sync::Mutex::new(t_face::FaceEngine::new()),
        )))
        .manage(t_cmds::IndexCancellation(std::sync::Arc::new(
            std::sync::Mutex::new(std::collections::HashMap::new()),
        )))
        .manage(t_cmds::ImportCancellation(std::sync::Arc::new(std::sync::Mutex::new(
            t_cmds::ImportState::default(),
        ))))
        .manage(t_face::FaceIndexCancellation(std::sync::Arc::new(
            std::sync::Mutex::new(false),
        )))
        .manage(t_face::FaceIndexingStatus(std::sync::Arc::new(
            std::sync::Mutex::new(false),
        )))
        .manage(t_face::FaceIndexProgressState(std::sync::Arc::new(
            std::sync::Mutex::new(t_face::FaceIndexProgress {
                current: 0,
                total: 0,
                faces_found: 0,
                phase: "indexing".to_string(),
            }),
        )))
        .manage(t_dedup::DedupState::default())
        .manage(t_similar::SimilarState::default())
        .setup(move |_app| {
            t_startup::mark(&_app.handle(), "setup-started");
            t_video::init_ffmpeg_path(&_app.handle());
            t_menu::install_app_menu(&_app.handle())?;

            #[cfg(not(target_os = "macos"))]
            if let Some(window) = _app.get_webview_window("main") {
                if let Err(e) = window.set_decorations(false) {
                    t_log::warn("window", &format!("Failed to disable main window decorations: {e}"));
                }
            }

            // tauri.windows.conf.json sets zoomHotkeysEnabled=true so wry sets
            // both IsZoomControlEnabled and IsPinchZoomEnabled to true at WebView
            // creation. That combination is what allows Chromium to synthesize
            // wheel+ctrlKey events for touchpad pinch. Touchscreen pinch is still
            // handled by our pointer-event logic (with `touch-action: none`).

            t_startup::mark(&_app.handle(), "database-started");
            // Create the database on startup
            match t_sqlite::create_db() {
                Ok(()) => {
                    t_startup::mark(&_app.handle(), "database-ready");
                    if let Ok(cfg) = t_config::load_app_config() {
                        metadata::xmp::set_xmp_sidecar_use_basename(
                            cfg.xmp_sidecar_naming == "basename",
                        );
                        metadata::google_takeout::set_google_takeout_import_enabled(
                            cfg.import_google_takeout_json,
                        );
                    }
                    if !is_standalone_launch {
                        if let Ok(library_id) = t_config::current_library_id() {
                            t_utils::spawn_background_embedding_worker(_app.handle().clone(), library_id);
                        }
                    }
                }
                Err(error) => {
                    t_startup::mark(&_app.handle(), "database-failed");
                    t_log::error("startup", &format!("Failed to initialize database: {error}"));
                }
            }

            metadata::xmp::writeback::start(_app.handle().clone());

            // Cleanup video cache
            t_video::init_video_cache(&_app.handle());

            if !t_sqlite::is_database_corrupted() {
                if let Err(e) = t_utils::restore_album_scopes(&_app.handle()) {
                    t_log::warn("startup", &format!("Failed to restore asset scopes: {e}"));
                }
            }
            if let Err(error) = t_http::init_original_media_server(_app.handle()) {
                t_log::error("startup", &format!("Failed to initialize original media server: {error}"));
            }

            t_startup::mark(&_app.handle(), "setup-ready");
            if is_standalone_launch {
                if let Some(main_win) = _app.get_webview_window("main") {
                    let _ = main_win.hide();
                }
                open_standalone_viewer_window(&_app.handle());
            }

            // Open devtools in development mode
            // #[cfg(debug_assertions)] // only include this block in debug builds
            // {
            //     let window = app.get_webview_window("main").unwrap();
            //     window.open_devtools();
            // }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }

            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Prevent the default close so we can decide what to do per platform.
                api.prevent_close();

                // macOS convention: closing the window hides it; the app stays
                // alive and can be reopened via the Dock icon (handled by
                // RunEvent::Reopen). Real quit keeps using the native Quit menu.
                #[cfg(target_os = "macos")]
                {
                    let _ = window.hide();
                }

                #[cfg(not(target_os = "macos"))]
                {
                    let app_handle = window.app_handle();

                    // Close every other window first (image viewer, settings, ...),
                    // then exit the process.
                    let windows = app_handle.webview_windows();
                    for (_, other_window) in windows {
                        if other_window.label() != "main" {
                            if let Err(err) = other_window.close() {
                                eprintln!("Failed to close window: {}", err);
                            }
                        }
                    }

                    app_handle.exit(0);
                }
            }
        })
        .on_menu_event(|app, event| {
            t_menu::handle_menu_event(app, event);
        })
        .invoke_handler(t_log::trace_invokes(tauri::generate_handler![
            t_log::log_frontend_error,
            t_startup::record_startup_stage,
            t_startup::finish_startup,
            t_startup::get_ai_initialization_status,
            t_drag::start_file_drag,
            t_drag::cancel_file_drag,
            // library
            t_cmds::get_app_config,
            t_cmds::get_standalone_launch_path,
            t_cmds::list_standalone_directory_files,
            t_cmds::get_standalone_file_metadata,
            t_cmds::load_gpx_tracks,
            t_cmds::open_main_window,
            t_cmds::get_system_theme,
            t_cmds::get_system_region_locale,
            t_cmds::get_supported_format_extensions,
            t_cmds::get_ffmpeg_backed_image_extensions,
            t_cmds::check_gstreamer_available,
            t_cmds::set_last_selected_item_index,
            t_cmds::get_thumbnail_cache_location,
            t_cmds::get_thumbnail_cache_migration_count,
            t_cmds::change_thumbnail_cache_location,
            t_cmds::cancel_thumbnail_cache_migration,
            t_cmds::get_db_storage_dir,
            t_cmds::is_using_custom_db_storage,
            t_cmds::change_db_storage_dir,
            t_cmds::reset_db_storage_dir,
            t_cmds::add_library,
            t_cmds::edit_library,
            t_cmds::remove_library,
            t_cmds::hide_library,
            t_cmds::reorder_libraries,
            t_cmds::switch_library,
            t_cmds::is_database_corrupted,
            t_cmds::get_library_info,
            t_cmds::get_thumbnail_cache_size,
            t_cmds::save_library_state,
            t_cmds::get_library_state,
            t_cmds::get_current_library_state,
            // album
            t_cmds::get_all_albums,
            t_cmds::get_all_album_folders,
            t_cmds::generate_directory_thumbnails,
            t_cmds::get_album,
            t_cmds::preview_album_relink,
            t_cmds::cancel_album_relink,
            t_cmds::relink_album,
            t_cmds::check_album_accessibility,
            t_cmds::recount_album,
            t_cmds::get_album_visible_counts,
            t_cmds::get_album_scan_counts,
            t_cmds::add_album,
            t_cmds::edit_album,
            t_cmds::remove_album,
            t_cmds::reorder_albums,
            t_cmds::set_album_cover,
            t_cmds::index_album,
            t_cmds::cancel_indexing,
            t_cmds::get_index_recovery_info,
            // folder
            t_cmds::select_folder,
            t_cmds::fetch_folder,
            t_cmds::count_folder,
            t_cmds::list_album_subfolders,
            t_cmds::create_folder,
            t_cmds::rename_folder,
            t_cmds::move_folder,
            t_cmds::move_folder_outside_library,
            t_cmds::copy_folder,
            t_cmds::delete_folder,
            t_cmds::prepare_folder_delete,
            t_cmds::delete_folder_permanently,
            t_cmds::reveal_path,
            t_cmds::open_external_url,
            t_cmds::set_desktop_wallpaper,
            t_cmds::get_external_app_display_name,
            t_cmds::open_file_with_app,
            t_cmds::open_files_with_app,
            t_cmds::pick_external_app,
            t_cmds::forget_external_app,
            t_cmds::seed_external_apps,
            // file query
            t_cmds::get_query_count_and_sum,
            t_cmds::get_query_time_line,
            t_cmds::get_query_files,
            t_cmds::get_grouped_query_rows,
            t_cmds::get_group_file_ids,
            t_cmds::get_grouped_file_position,
            t_cmds::get_query_file_ids,
            t_cmds::get_library_visible_counts,
            t_cmds::get_query_file_position,
            // smart album
            t_cmds::get_smart_query_count_and_sum,
            t_cmds::get_smart_query_time_line,
            t_cmds::get_smart_query_files,
            t_cmds::get_smart_grouped_query_rows,
            t_cmds::get_smart_group_file_ids,
            t_cmds::get_smart_query_file_ids,
            t_cmds::get_smart_query_file_position,
            // collection
            t_cmds::list_collections,
            t_cmds::get_collection_counts,
            t_cmds::create_collection,
            t_cmds::rename_collection,
            t_cmds::delete_collection,
            t_cmds::reorder_collections,
            t_cmds::add_files_to_collection,
            t_cmds::remove_files_from_collection,
            t_cmds::get_collection_selection_counts,
            t_cmds::clear_collection,
            t_cmds::get_collection_file_ids,
            t_cmds::get_file_collections,
            t_cmds::get_collection_count_and_sum,
            t_cmds::get_collection_files,
            t_cmds::get_collection_grouped_query_rows,
            t_cmds::get_collection_group_file_ids,
            t_cmds::get_collection_query_file_ids,
            // folder file query
            t_cmds::get_files_by_ids,
            t_cmds::get_folder_files,
            t_cmds::sync_album_folder_mtimes,
            t_cmds::reconcile_raw_jpeg_pairs,
            t_cmds::refresh_album_folders,
            t_cmds::is_directory_accessible,
            t_cmds::get_folder_thumb_count,
            // file operations
            t_cmds::edit_image,
            t_image_edits::load_image_versions,
            t_image_edits::change_image_version,
            t_cmds::render_montage,
            t_cmds::copy_edited_image,
            t_cmds::copy_images,
            t_cmds::copy_file_paths,
            t_cmds::rename_file,
            t_cmds::preview_batch_rename,
            t_cmds::batch_rename_files,
            t_cmds::move_file,
            t_cmds::move_file_outside_library,
            t_cmds::copy_file,
            t_cmds::import_file,
            t_cmds::import_files,
            t_cmds::import_and_organize,
            t_cmds::cancel_import_and_organize,
            t_cmds::import_url,
            t_cmds::import_from_drag,
            t_cmds::get_drag_payload,
            t_cmds::import_file_bytes,
            t_cmds::has_importable_clipboard,
            t_cmds::import_clipboard,
            t_cmds::delete_file,
            t_cmds::delete_file_permanently,
            t_cmds::delete_db_file,
            t_cmds::batch_delete_files,
            // file metadata
            t_cmds::preview_geo_location,
            t_cmds::get_geo_i18n,
            t_cmds::search_geo_locations,
            t_cmds::preview_native_capture,
            t_cmds::edit_capture_metadata,
            t_cmds::edit_file_metadata,
            t_cmds::clean_unused_thumbnail_cache,
            t_cmds::get_file_thumb,
            t_cmds::get_file_thumb_by_id,
            t_cmds::get_file_thumbs,
            t_cmds::get_file_info,
            t_cmds::get_file_metadata_details,
            t_cmds::cancel_file_metadata_requests,
            t_cmds::update_file_info,
            t_cmds::begin_file_transfer_batch,
            t_cmds::end_file_transfer_batch,
            t_cmds::begin_file_refresh_batch,
            t_cmds::end_file_refresh_batch,
            t_cmds::refresh_selected_file_info,
            t_cmds::change_video_thumbnail,
            t_cmds::is_cloud_only_file,
            t_cmds::prepare_motion_photo_video,
            t_cmds::add_file_to_db,
            t_cmds::check_file_exists,
            t_cmds::check_file_accessibility,
            t_cmds::set_file_rotate,
            t_cmds::get_file_has_tags,
            // favorite
            t_cmds::get_favorite_folders,
            t_cmds::get_folder_favorite,
            t_cmds::set_folder_favorite,
            t_cmds::get_folder_search_excluded,
            t_cmds::set_folder_search_excluded,
            t_cmds::set_file_favorite,
            t_cmds::set_file_rating,
            t_cmds::set_file_culling_flag,
            t_cmds::batch_update_file_metadata,
            // xmp
            t_cmds::get_xmp_import_settings,
            t_cmds::set_xmp_import_settings,
            t_cmds::get_xmp_person_group_mapping,
            t_cmds::set_xmp_person_group_mapping,
            t_cmds::get_xmp_sidecar_naming,
            t_cmds::set_xmp_sidecar_naming,
            t_cmds::get_google_takeout_import,
            t_cmds::set_google_takeout_import,
            t_cmds::save_xmp_metadata,
            t_cmds::has_xmp_sidecar,
            t_cmds::read_xmp_metadata,
            t_cmds::get_xmp_writeback_status,
            t_cmds::set_xmp_auto_write,
            t_cmds::resolve_xmp_writeback,
            // tag
            t_cmds::get_all_tags,
            t_cmds::get_tag_counts,
            t_cmds::get_tag_name,
            t_cmds::create_tag,
            t_cmds::move_tag,
            t_cmds::get_tag_subtree_info,
            t_cmds::rename_tag,
            t_cmds::delete_tag,
            t_cmds::delete_tags,
            t_cmds::get_tags_for_file,
            t_cmds::get_card_labels,
            t_cmds::add_tag_to_file,
            t_cmds::remove_tag_from_file,
            t_cmds::get_tag_selection_counts,
            t_cmds::apply_tags_to_files,
            // calendar
            t_cmds::get_taken_dates,
            // camera
            t_cmds::get_camera_info,
            t_cmds::get_lens_info,
            // location
            t_cmds::get_location_info,
            t_cmds::get_gps_map_points,
            // settings
            t_cmds::get_package_info,
            t_cmds::get_build_time,
            t_cmds::get_storage_file_info,
            // ai
            t_cmds::check_ai_status,
            t_cmds::get_image_search_model_status,
            t_cmds::set_image_search_model,
            t_cmds::download_multilingual_image_search_model,
            t_cmds::cancel_multilingual_image_search_model_download,
            t_cmds::generate_embedding,
            t_cmds::suggest_tags_for_file,
            t_cmds::search_similar_images,
            // person (face recognition)
            t_cmds::index_faces,
            t_cmds::cancel_face_index,
            t_cmds::reset_faces,
            t_cmds::is_face_indexing,
            t_cmds::get_face_stats,
            t_cmds::get_persons,
            t_cmds::get_persons_page,
            t_cmds::get_person_groups,
            t_cmds::create_person_group,
            t_cmds::rename_person_group,
            t_cmds::delete_person_group,
            t_cmds::reorder_person_groups,
            t_cmds::set_person_groups,
            t_cmds::get_person_group_memberships,
            t_cmds::merge_persons,
            t_cmds::remove_faces_from_person,
            t_cmds::reassign_faces,
            t_cmds::add_manual_face,
            t_cmds::get_face_action_undo_snapshot,
            t_cmds::undo_face_action,
            t_cmds::ignore_faces,
            t_cmds::set_person_hidden,
            t_cmds::set_person_pinned,
            t_cmds::set_person_cover_face,
            t_cmds::get_file_faces,
            t_cmds::search_person_names,
            t_cmds::rename_person,
            t_cmds::set_person_birth_date,
            t_cmds::delete_person,
            t_cmds::get_faces_for_file,
            t_af_area::get_af_areas,
            t_cmds::get_person_thumbnail,
            // dedup
            t_cmds::dedup_start_scan,
            t_cmds::dedup_get_scan_status,
            t_cmds::dedup_cancel_scan,
            t_cmds::dedup_list_groups,
            t_cmds::dedup_get_overview,
            t_cmds::dedup_set_keep,
            t_cmds::dedup_get_group_items,
            t_cmds::dedup_delete,
            t_cmds::similar_start_scan,
            t_cmds::similar_get_scan_status,
            t_cmds::similar_cancel_scan,
            t_cmds::similar_get_eligible_count,
            t_cmds::similar_list_groups,
            t_cmds::similar_get_overview,
            t_cmds::similar_get_group,
            t_cmds::similar_set_keep,
            t_cmds::similar_has_scan,
            // video
            t_video::prepare_video,
            t_http::original_media_base_url,
            t_video::cancel_video_prepare,
            t_video::clear_video_cache,
            // backup / restore
            t_cmds::get_db_storage_info,
            t_cmds::backup_databases,
            t_cmds::parse_backup_file,
            t_cmds::restore_databases,
        ]))
        .build(context);

    match run_result {
        Ok(app) => {
            app.run(move |app_handle, event| match event {
                tauri::RunEvent::Ready => {
                    t_log::info("app", "Application ready");
                    if aptabase_enabled {
                        let age_bucket = t_config::get_or_init_install_age_bucket();
                        let props = serde_json::json!({ "age_bucket": age_bucket });
                        let _ = app_handle.track_event("app_started", Some(props));
                    }
                }
                tauri::RunEvent::Exit { .. } => {
                    t_log::info("app", "Application exiting");
                    metadata::xmp::writeback::shutdown();
                    t_utils::clear_active_index_markers_on_exit();
                    t_log::flush_pending();
                }

                // macOS: opening a media file via Finder "Open With" or default app.
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Opened { urls } => {
                    if let Some(path) = urls.into_iter().find_map(|url| {
                        let p = url.to_file_path().ok()?;
                        (p.is_file() && t_cmds::classify_standalone_file_type(&p).is_some())
                            .then(|| p.to_string_lossy().into_owned())
                    }) {
                        if let Some(state) = app_handle.try_state::<t_cmds::StandaloneLaunchState>() {
                            if let Ok(mut guard) = state.0.lock() {
                                *guard = Some(path.clone());
                            }
                        }
                        if let Some(win) = app_handle.get_webview_window("standalone-viewer") {
                            let _ = win.emit("standalone-open-file", path);
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        } else {
                            open_standalone_viewer_window(app_handle);
                        }
                    }
                }
                // macOS: clicking the Dock icon of a running app reopens it.
                // When the main window is hidden (closed-to-hide), show it again.
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => {
                    if let Some(window) = app_handle.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
                _ => {}
            });
        }
        Err(err) => {
            t_log::error("app", &format!("Error while running application: {err}"));
            t_log::flush_pending();
        }
    }
}

fn resolve_standalone_launch_arg(arg: &str) -> Option<String> {
    if arg.is_empty() || arg.starts_with('-') {
        return None;
    }
    let raw_path = if arg.starts_with("file://") {
        tauri::Url::parse(arg)
            .ok()
            .and_then(|url| url.to_file_path().ok())?
    } else {
        std::path::PathBuf::from(arg)
    };
    let resolved = std::fs::canonicalize(&raw_path)
        .or_else(|_| std::path::absolute(&raw_path))
        .ok()?;
    let clean = t_utils::strip_windows_verbatim_prefix(resolved);
    (clean.is_file() && t_cmds::classify_standalone_file_type(&clean).is_some())
        .then(|| clean.to_string_lossy().into_owned())
}

fn open_standalone_viewer_window(app_handle: &tauri::AppHandle) {
    if let Some(win) = app_handle.get_webview_window("standalone-viewer") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        return;
    }
    let builder = tauri::WebviewWindowBuilder::new(
        app_handle,
        "standalone-viewer",
        tauri::WebviewUrl::App("/image-viewer?standalone=1".into()),
    )
    .title("Lap")
    .inner_size(1200.0, 800.0)
    .min_inner_size(800.0, 600.0)
    .resizable(true)
    .visible(false);
    #[cfg(target_os = "macos")]
    let builder = builder
        .decorations(true)
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .accept_first_mouse(true);
    #[cfg(target_os = "windows")]
    let builder = builder
        .decorations(false)
        .transparent(true)
        .zoom_hotkeys_enabled(true);
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let builder = builder.decorations(false).transparent(false);
    match builder.build() {
        Ok(window) => {
            let handle = app_handle.clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::Destroyed = event {
                    let main_visible = handle
                        .get_webview_window("main")
                        .and_then(|w| w.is_visible().ok())
                        .unwrap_or(false);
                    if !main_visible {
                        handle.exit(0);
                    }
                }
            });
        }
        Err(err) => {
            t_log::error("window", &format!("Failed to open standalone viewer window: {err}"));
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_fullscreen {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{GetWindowLongW, GWL_STYLE, WM_NCCALCSIZE, WS_CAPTION},
        },
    };

    pub(super) fn install(hwnd: HWND) -> std::io::Result<()> {
        if unsafe { SetWindowSubclass(hwnd, Some(fullscreen_client_area), 1, 0) }.as_bool() {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    unsafe extern "system" fn fullscreen_client_area(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if message == WM_NCCALCSIZE && wparam.0 != 0 {
            let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
            // Tao keeps WS_CAPTION for normal undecorated windows and removes it
            // for fullscreen. Skip Tao's maximized work-area clipping in that mode.
            if style & WS_CAPTION.0 == 0 {
                return LRESULT(0);
            }
        }
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }
}

#[cfg(test)]
mod standalone_launch_tests {
    use super::resolve_standalone_launch_arg;

    #[test]
    fn resolves_file_uri_and_relative_paths_to_absolute_file() {
        let dir = std::env::temp_dir().join(format!("lap-standalone-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample photo.jpg");
        std::fs::write(&file, b"\xFF\xD8\xFF\xD9").unwrap();

        let uri = tauri::Url::from_file_path(&file).unwrap().to_string();
        let resolved_from_uri = resolve_standalone_launch_arg(&uri).expect("file:// URI resolves");
        assert!(std::path::Path::new(&resolved_from_uri).is_absolute());
        assert_eq!(
            std::fs::canonicalize(&resolved_from_uri).unwrap(),
            std::fs::canonicalize(&file).unwrap()
        );

        let flag = resolve_standalone_launch_arg("--flag");
        assert!(flag.is_none());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
