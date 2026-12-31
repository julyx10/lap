use tauri::{Builder, Manager, Wry};

use crate::{t_image, t_sqlite};
use crate::t_raw_display::{RawDisplayOptions, RawPreviewMode};

fn edited_display(file: &t_sqlite::AFile, options: RawDisplayOptions) -> Result<Option<(String, crate::t_image_edits::ActiveEdit)>, String> {
    if options.prefer_pair && file.media_subtype.as_deref() == Some("raw_jpeg_pair") {
        if let Some(id) = file.live_photo_video_id {
            if file.paired_edit_version_id.is_none() { return Ok(None); }
            if let Some(edit) = crate::t_image_edits::active(id)? {
                if let Some(companion) = t_sqlite::AFile::get_file_info(id)? {
                    if let Some(path) = companion.file_path.filter(|path| std::path::Path::new(path).is_file()) {
                        return Ok(Some((path, edit)));
                    }
                }
            }
            return Ok(None);
        }
    }
    if file.edit_version_id.is_none() { return Ok(None); }
    let Some(path) = file.file_path.clone() else { return Ok(None); };
    Ok(crate::t_image_edits::active(file.id.unwrap_or_default())?.map(|edit| (path, edit)))
}

fn text_response(status: http::StatusCode, body: &str) -> http::Response<Vec<u8>> {
    http::Response::builder()
        .status(status)
        .header(http::header::CONTENT_TYPE, "text/plain")
        .header(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(http::header::ACCESS_CONTROL_ALLOW_METHODS, "GET, OPTIONS")
        .header(http::header::ACCESS_CONTROL_ALLOW_HEADERS, "*")
        .body(body.as_bytes().to_vec())
        .unwrap()
}

pub(crate) fn detect_image_mime(data: &[u8]) -> &'static str {
    if data.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if data.starts_with(&[0x47, 0x49, 0x46, 0x38]) {
        "image/gif"
    } else if data.starts_with(&[0x49, 0x49, 0x2A, 0x00])
        || data.starts_with(&[0x4D, 0x4D, 0x00, 0x2A])
        || data.starts_with(&[0x4D, 0x4D, 0x00, 0x2B])
        || data.starts_with(&[0x49, 0x49, 0x2B, 0x00])
    {
        "image/tiff"
    } else if data.starts_with(b"BM") {
        "image/bmp"
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        detect_isobmff_mime(data)
    }
}

fn detect_isobmff_mime(data: &[u8]) -> &'static str {
    if data.len() < 16 || &data[4..8] != b"ftyp" {
        return "application/octet-stream";
    }

    let box_size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if box_size < 16 || box_size > data.len() {
        return "application/octet-stream";
    }

    match &data[8..12] {
        b"avif" | b"avis" => "image/avif",
        b"heic" | b"heix" | b"hevc" | b"hevx" => "image/heic",
        b"mif1" | b"heif" => "image/heif",
        _ => {
            for brand in data[16..box_size].chunks(4) {
                if brand.len() < 4 {
                    break;
                }
                match brand {
                    b"avif" | b"avis" => return "image/avif",
                    b"heic" | b"heix" | b"hevc" | b"hevx" => {
                        return "image/heic";
                    }
                    b"mif1" | b"heif" => return "image/heif",
                    _ => {}
                }
            }
            "application/octet-stream"
        }
    }
}

fn image_response(data: Vec<u8>) -> http::Response<Vec<u8>> {
    http::Response::builder()
        .status(http::StatusCode::OK)
        .header(http::header::CONTENT_TYPE, detect_image_mime(&data))
        .header(http::header::CACHE_CONTROL, "max-age=31536000, immutable")
        .header(http::header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(http::header::ACCESS_CONTROL_ALLOW_METHODS, "GET, OPTIONS")
        .header(http::header::ACCESS_CONTROL_ALLOW_HEADERS, "*")
        .body(data)
        .unwrap()
}

fn raw_display_options(query: Option<&str>) -> RawDisplayOptions {
    let mut options = RawDisplayOptions::default();
    for pair in query.unwrap_or_default().split('&') {
        match pair {
            "rawPreviewMode=embedded" => options.mode = RawPreviewMode::Embedded,
            "rawPreviewMode=rendered" => options.mode = RawPreviewMode::Rendered,
            "rawAutoBright=true" => options.auto_bright = true,
            "rawPairDisplay=jpeg" => options.prefer_pair = true,
            _ => {}
        }
    }
    options
}

fn raw_image_response(data: Vec<u8>) -> http::Response<Vec<u8>> {
    let mut response = image_response(data);
    // Revalidate external companion changes even when the RAW itself is unchanged.
    response.headers_mut().insert(http::header::CACHE_CONTROL, http::HeaderValue::from_static("no-cache"));
    response
}

fn raw_preview_response(data: Vec<u8>, source: &'static str, unavailable: bool, pair: &'static str) -> http::Response<Vec<u8>> {
    let mut response = raw_image_response(data);
    let headers = response.headers_mut();
    headers.insert("X-Raw-Source", http::HeaderValue::from_static(source));
    headers.insert("X-Raw-Embedded-Unavailable", http::HeaderValue::from_static(if unavailable { "true" } else { "false" }));
    headers.insert("X-Raw-Pair", http::HeaderValue::from_static(pair));
    headers.insert(http::header::ACCESS_CONTROL_EXPOSE_HEADERS, http::HeaderValue::from_static("X-Raw-Source, X-Raw-Embedded-Unavailable, X-Raw-Pair"));
    response
}

pub fn register_protocols(builder: Builder<Wry>) -> Builder<Wry> {
    builder
        .register_asynchronous_uri_scheme_protocol("thumb", |_ctx, request, responder| {
            // URL format: thumb://localhost/{library_id}/{file_id}
            // library_id is also used for cache namespace isolation.
            let path = request.uri().path();
            let mut segments = path.trim_start_matches('/').split('/');
            let library_id = segments.next().unwrap_or("default").to_string();
            let file_id_str = segments.next().unwrap_or("");
            let file_id: i64 = file_id_str.parse().unwrap_or(0);

            if library_id.is_empty() || file_id <= 0 {
                responder.respond(text_response(
                    http::StatusCode::BAD_REQUEST,
                    "invalid file_id",
                ));
                return;
            }

            let options = raw_display_options(request.uri().query());
            let query = request.uri().query().unwrap_or_default();
            let thumbnail_size = query.split('&').find_map(|p| p.strip_prefix("size=").and_then(|v| v.parse::<u32>().ok()))
                .unwrap_or(512).clamp(64,2048);
            let repair = query.split('&').any(|p| p == "repair=true");
            let app = _ctx.app_handle().clone();
            tauri::async_runtime::spawn(async move {
                let lookup_library = library_id.clone();
                let lookup = tauri::async_runtime::spawn_blocking(move || {
                    crate::t_cmds::with_current_library(&lookup_library, || {
                        let file = t_sqlite::AFile::get_file_info(file_id)?.ok_or("File not found")?;
                        let edited = edited_display(&file, options)?;
                        let cached = if !repair && edited.is_none() {
                            let path = file.file_path.as_deref().unwrap_or_default();
                            t_sqlite::AThumb::get_thumb_if_available(file_id, path, false, file.album_accessible)?
                                .and_then(|thumb| thumb.thumb_data)
                        } else { None };
                        Ok((file, edited, cached))
                    })
                }).await;
                let (file, edited, cached) = match lookup {
                    Ok(Ok(value)) => value,
                    _ => { responder.respond(text_response(http::StatusCode::NOT_FOUND, "file not found")); return; }
                };
                if let Some((path, edit)) = edited {
                    responder.respond(match edit.bytes(&library_id, &path, Some(thumbnail_size), file.album_id, false, false, None).await {
                        Ok(data) => raw_image_response(data),
                        Err(_) => text_response(http::StatusCode::NOT_FOUND, "edited thumbnail not available"),
                    });
                    return;
                }
                if let Some(data) = cached {
                    responder.respond(if file.file_type == Some(3) { raw_image_response(data) } else { image_response(data) });
                    return;
                }
                let _progress_guard = t_sqlite::BackgroundThumbProgressGuard::start(app.clone(), library_id.clone());
                let permits = t_sqlite::thumb_background_generation_permits();
                let Ok(permit) = permits.acquire_owned().await else {
                    responder.respond(text_response(http::StatusCode::SERVICE_UNAVAILABLE, "thumbnail queue closed")); return;
                };
                let result = tauri::async_runtime::spawn_blocking(move || {
                    let _permit = permit;
                    crate::t_cmds::with_current_library(&library_id, || {
                        let file = t_sqlite::AFile::get_file_info(file_id)?.ok_or("File not found")?;
                        let previous = t_sqlite::AThumb::fetch_record(file_id)?.and_then(|(thumb, _)| thumb.id);
                        let thumb = t_sqlite::AThumb::get_or_create_thumb(file_id, file.file_path.as_deref().unwrap_or_default(),
                            file.file_type.unwrap_or(0), file.e_orientation.unwrap_or(1) as i32,
                            thumbnail_size, options, repair && t_sqlite::AThumb::auto_repair_allowed(&file, thumbnail_size, options), file.duration.filter(|&d| d > 0).map(|d| d as u64), None, repair)?;
                        if repair && thumb.as_ref().is_some_and(|thumb| thumb.error_code == 0 && thumb.thumb_data.is_some()
                            && previous != thumb.id) {
                            use tauri::Emitter;
                            let _ = app.emit("thumbnail_ready", serde_json::json!({ "library_id": library_id, "album_id": file.album_id,
                                "file_ids": [file_id], "invalidate": true, "metadata_changed": false }));
                        }
                        if let Some(thumb) = thumb {
                            if let Some(data) = thumb.thumb_data { return Ok(Some((data, file.file_type == Some(3)))); }
                        }
                        Ok(None)
                    })
                }).await;
                responder.respond(match result {
                    Ok(Ok(Some((data, raw)))) => if raw { raw_image_response(data) } else { image_response(data) },
                    _ => text_response(http::StatusCode::NOT_FOUND, "thumbnail not found"),
                });
            });
        })
        .register_asynchronous_uri_scheme_protocol("preview", |ctx, request, responder| {
            // URL format: preview://localhost/{library_id}/{file_id}?rawPreviewMode=embedded
            // library_id isolates browser caches and guards stale requests after a library switch
            let path = request.uri().path();
            let file_id_str = path.rsplit('/').next().unwrap_or("");
            let file_id: i64 = file_id_str.parse().unwrap_or(0);
            let options = raw_display_options(request.uri().query());
            let cached_only = request.uri().query().unwrap_or_default().split('&')
                .any(|param| param == "cachedOnly=true");
            let for_editing = request.uri().query().unwrap_or_default().split('&')
                .any(|param| param == "forEditing=true");
            let has_raw_mode = request.uri().query().unwrap_or_default().split('&')
                .any(|param| param.starts_with("rawPreviewMode="));
            let full_size = request.uri().query().unwrap_or_default().split('&')
                .any(|param| param == "rawFullSize=true");
            let raw_request = request.uri().query().unwrap_or_default().split('&')
                .find_map(|param| param.strip_prefix("rawViewerId="))
                .map(t_image::register_raw_preview_request);

            if path.starts_with("/standalone/") {
                let standalone_path = request
                    .uri()
                    .query()
                    .unwrap_or_default()
                    .split('&')
                    .find_map(|param| param.strip_prefix("filePath="))
                    .and_then(|raw| {
                        let plus_fixed = raw.replace('+', " ");
                        percent_encoding::percent_decode_str(&plus_fixed)
                            .decode_utf8()
                            .ok()
                            .map(|s| s.into_owned())
                    });
                let Some(file_path) = standalone_path else {
                    responder.respond(text_response(
                        http::StatusCode::BAD_REQUEST,
                        "missing filePath",
                    ));
                    return;
                };
                let canonical_path = match std::fs::canonicalize(&file_path) {
                    Ok(p) if p.is_file() => p,
                    _ => {
                        responder.respond(text_response(
                            http::StatusCode::NOT_FOUND,
                            "preview not found",
                        ));
                        return;
                    }
                };
                let file_type = crate::t_cmds::classify_standalone_file_type(&canonical_path);
                let is_raw = match file_type {
                    Some(3) => true,
                    Some(1) => false,
                    _ => {
                        responder.respond(text_response(
                            http::StatusCode::FORBIDDEN,
                            "unsupported standalone file type",
                        ));
                        return;
                    }
                };
                let allowed_dir = ctx
                    .app_handle()
                    .try_state::<crate::t_cmds::StandaloneLaunchState>()
                    .and_then(|state| state.0.lock().ok().and_then(|g| g.clone()))
                    .and_then(|launch_path| {
                        std::path::Path::new(&launch_path)
                            .parent()
                            .and_then(|parent| std::fs::canonicalize(parent).ok())
                    });
                if !allowed_dir
                    .as_ref()
                    .is_some_and(|dir| canonical_path.starts_with(dir))
                {
                    responder.respond(text_response(
                        http::StatusCode::FORBIDDEN,
                        "standalone path outside active directory",
                    ));
                    return;
                }
                let canonical_str = canonical_path.to_string_lossy().into_owned();
                tauri::async_runtime::spawn(async move {
                    if is_raw {
                        let response = match t_image::get_raw_preview_cached(&canonical_str, options, full_size, raw_request).await {
                            Ok((data, source, unavailable)) => raw_preview_response(data, source, unavailable, ""),
                            Err(_) => text_response(http::StatusCode::NOT_FOUND, "RAW preview not found"),
                        };
                        responder.respond(response);
                        return;
                    }
                    let response = match t_image::get_file_image_bytes_cached(&canonical_str, options).await {
                        Ok(data) => image_response(data),
                        Err(_) => text_response(http::StatusCode::NOT_FOUND, "preview not found"),
                    };
                    responder.respond(response);
                });
                return;
            }

            if file_id <= 0 {
                responder.respond(text_response(
                    http::StatusCode::BAD_REQUEST,
                    "invalid file_id",
                ));
                return;
            }

            let library_id = path.trim_start_matches('/').split('/').next().unwrap_or("default").to_string();
            tauri::async_runtime::spawn(async move {
                // Scheme callbacks can run on the UI thread. Never wait for a
                // library lock, configuration IO or SQLite there.
                let lookup_library = library_id.clone();
                let lookup = tauri::async_runtime::spawn_blocking(move || {
                    crate::t_cmds::with_current_library(&lookup_library, || {
                        let file = t_sqlite::AFile::get_file_info(file_id)?
                            .ok_or_else(|| "File not found".to_string())?;
                        let companion = if !options.prefer_pair {
                            None
                        } else if cached_only && file.media_subtype.as_deref() == Some("raw_jpeg_pair") {
                            file.live_photo_video_id.and_then(|id| t_sqlite::AFile::get_file_info(id).ok().flatten())
                        } else {
                            crate::t_raw_display::paired_file(file_id, options)
                        };
                        let edited = if !for_editing {
                            if let Some(companion) = companion.as_ref() {
                                edited_display(companion, RawDisplayOptions::default())?
                            } else {
                                edited_display(&file, options)?
                            }
                        } else { None };
                        Ok((file, companion, edited))
                    })
                }).await;
                let (file, companion, edited) = match lookup {
                    Ok(Ok(files)) => files,
                    _ => {
                        responder.respond(text_response(http::StatusCode::NOT_FOUND, "file not found"));
                        return;
                    }
                };
                let is_raw = file.file_type == Some(3);
                let file_path = match file.file_path {
                    Some(path) if !path.is_empty() => path,
                    _ => {
                        responder.respond(text_response(http::StatusCode::NOT_FOUND, "file path not found"));
                        return;
                    }
                };
                if let Some((path, edit)) = edited {
                    let pair_label = companion.as_ref().and_then(|file| file.file_path.as_ref()).map(|path| {
                        if t_image::is_heic_path(path) { "HEIC" } else { "JPEG" }
                    }).unwrap_or("");
                    let result = edit.bytes(&library_id, &path, None, None, full_size, cached_only, raw_request).await;
                    let response = match result {
                        Ok(data) if is_raw => raw_preview_response(data, if companion.is_some() { "pair" } else { edit.raw_source() }, false, pair_label),
                        Ok(data) => raw_image_response(data),
                        Err(_) => text_response(http::StatusCode::NOT_FOUND, "edited preview not available"),
                    };
                    responder.respond(response);
                    return;
                }
                if cached_only {
                    let paired_cache = options.prefer_pair.then(|| companion.as_ref()
                        .and_then(|file| file.file_path.as_deref())
                        .and_then(|path| t_image::get_cached_preview_bytes(path, options))).flatten();
                    let data = paired_cache.or_else(|| t_image::get_cached_preview_bytes(&file_path, options));
                    let mut response = match data {
                        Some(data) => image_response(data),
                        None => text_response(http::StatusCode::NOT_FOUND, "cached preview not found"),
                    };
                    response.headers_mut().insert(http::header::CACHE_CONTROL, http::HeaderValue::from_static("no-store"));
                    responder.respond(response);
                    return;
                }
                if for_editing {
                    if is_raw && has_raw_mode {
                        responder.respond(match t_image::get_editable_raw_bytes(&file_path, options).await {
                            Ok(data) => image_response(data),
                            Err(_) => text_response(http::StatusCode::NOT_FOUND, "editable RAW preview not found"),
                        });
                        return;
                    }
                    // Use exactly the same pixels (including decoder fallbacks)
                    // that get_edited_image applies the crop and adjustments to.
                    let result = tauri::async_runtime::spawn_blocking(move || {
                        tauri::async_runtime::block_on(t_image::get_editable_preview_bytes(&file_path))
                    }).await;
                    responder.respond(match result {
                        Ok(Ok(Some(data))) => image_response(data),
                        _ => text_response(http::StatusCode::NOT_FOUND, "editable preview not found"),
                    });
                    return;
                }
                let pair_label = companion.as_ref().and_then(|file| file.file_path.as_ref()).map(|path| {
                    if t_image::is_heic_path(path) { "HEIC" } else { "JPEG" }
                }).unwrap_or("");
                if options.prefer_pair {
                    if let Some(path) = companion.and_then(|file| file.file_path) {
                        if let Ok(data) = t_image::get_file_image_bytes_cached(&path, options).await {
                            if image::load_from_memory(&data).is_ok() {
                                responder.respond(raw_preview_response(data, "pair", false, pair_label));
                                return;
                            }
                        }
                    }
                }
                if is_raw {
                    let response = match t_image::get_raw_preview_cached(&file_path, options, full_size, raw_request).await {
                        Ok((data, source, unavailable)) => raw_preview_response(data, source, unavailable, pair_label),
                        Err(_) => text_response(http::StatusCode::NOT_FOUND, "RAW preview not found"),
                    };
                    responder.respond(response);
                    return;
                }
                let response = match t_image::get_file_image_bytes_cached(&file_path, options).await {
                    Ok(data) => image_response(data),
                    Err(_) => text_response(http::StatusCode::NOT_FOUND, "preview not found"),
                };
                responder.respond(response);
            });
        })
}

#[cfg(test)]
mod raw_display_tests {
    use super::*;

    #[test]
    fn raw_display_protocol_parses_modes_and_pair_policy() {
        let options = raw_display_options(Some("v=42&rawPreviewMode=rendered&rawPairDisplay=jpeg"));
        assert_eq!(options.mode, RawPreviewMode::Rendered);
        assert!(options.prefer_pair);
        assert_eq!(raw_display_options(Some("rawPreviewMode=embedded")).mode, RawPreviewMode::Embedded);
        assert!(raw_display_options(Some("rawPreviewMode=embedded&rawAutoBright=true")).auto_bright);
        assert!(!raw_display_options(None).prefer_pair);
    }
}
