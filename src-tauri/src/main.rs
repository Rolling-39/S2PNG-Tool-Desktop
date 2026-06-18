#![windows_subsystem = "windows"]

mod s2png_impl;

use s2png_impl::{
    buffer_to_png, discover_chunks, file_to_png, init_rc4, merge_decode_chunks,
    png_to_file, read_file_chunked, split_encode_file,
    write_file_chunked,
};

use serde_json::json;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager};

static CANCEL_FLAG: AtomicBool = AtomicBool::new(false);

// ── Window Controls ──

#[tauri::command]
fn minimize_window(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.minimize(); }
}
#[tauri::command]
fn toggle_maximize_window(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        if w.is_maximized().unwrap_or(false) { let _ = w.unmaximize(); }
        else { let _ = w.maximize(); }
    }
}
#[tauri::command]
fn close_app_window(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") { let _ = w.close(); }
}

// ── Cancel Support ──

#[tauri::command]
fn cancel_operation() { CANCEL_FLAG.store(true, Ordering::SeqCst); }
#[tauri::command]
fn reset_cancel_flag() { CANCEL_FLAG.store(false, Ordering::SeqCst); }
fn is_cancelled() -> bool { CANCEL_FLAG.load(Ordering::SeqCst) }

// ── Single-file encode (streaming with real progress) ──

#[tauri::command]
async fn encode_file_stream(
    app: AppHandle,
    input_path: String,
    output_path: String,
    hex_key: Option<String>,
    width: u32,
    square: bool,
    banner: String,
) -> Result<String, String> {
    let app2 = app.clone();
    let app3 = app.clone();
    let input = PathBuf::from(&input_path);
    let output = PathBuf::from(&output_path);

    let mut key_opt = if let Some(ref hk) = hex_key {
        Some(init_rc4(hk)?)
    } else { None };

    // Phase 1: read file with smooth progress (0 → 80%)
    let data = tokio::task::spawn_blocking(move || {
        if is_cancelled() { return Err("cancelled".to_string()); }
        read_file_chunked(&input, |pct| {
            let _ = app2.emit("encode-progress", json!({ "percent": pct * 4 / 5 }));
        })
    }).await.map_err(|e| e.to_string())??;

    if is_cancelled() { return Err("cancelled".to_string()); }

    // Phase 2: encode PNG (80 → 100%)
    let out2 = output.clone();
    let banner2 = banner.clone();
    tokio::task::spawn_blocking(move || {
        let _ = app3.emit("encode-progress", json!({ "percent": 85, "msg": "编码中..." }));
        if is_cancelled() { return Err("cancelled".to_string()); }

        buffer_to_png(&data, &out2, &mut key_opt, width, square, &banner2)?;

        if is_cancelled() {
            let _ = std::fs::remove_file(&out2);
            return Err("cancelled".to_string());
        }
        let _ = app3.emit("encode-progress", json!({ "percent": 100 }));
        Ok(out2.to_string_lossy().to_string())
    }).await.map_err(|e| e.to_string())?
}

// ── Single-file decode (streaming with real progress) ──

#[tauri::command]
async fn decode_file_stream(
    app: AppHandle,
    input_path: String,
    output_path: String,
    hex_key: Option<String>,
) -> Result<String, String> {
    let app2 = app.clone();
    let input = PathBuf::from(&input_path);
    let output = PathBuf::from(&output_path);

    let mut key_opt = if let Some(ref hk) = hex_key {
        Some(init_rc4(hk)?)
    } else { None };

    // Phase 1: read PNG file + decode (0 → 50%)
    let data = tokio::task::spawn_blocking(move || {
        if is_cancelled() { return Err("cancelled".to_string()); }
        // Read input PNG with progress
        let raw = read_file_chunked(&input, |pct| {
            let _ = app2.emit("decode-progress", json!({ "percent": pct * 3 / 10 }));
        })?;
        if is_cancelled() { return Err("cancelled".to_string()); }
        let _ = app2.emit("decode-progress", json!({ "percent": 35, "msg": "解码中..." }));
        // Decode PNG from the bytes we just read
        let img = image::ImageReader::new(std::io::Cursor::new(raw))
            .with_guessed_format()
            .map_err(|e| format!("can't read image: {}", e))?
            .decode()
            .map_err(|e| format!("can't decode PNG: {}", e))?;
        let bytes = img.into_rgb8().into_raw();
        let len = bytes.len();

        // Extract size
        let size = if len >= 9 {
            let mut sb = [0u8; 8];
            sb[0]=bytes[len-9]; sb[1]=bytes[len-8]; sb[2]=bytes[len-7];
            sb[3]=bytes[len-6]; sb[4]=bytes[len-5]; sb[5]=bytes[len-4];
            sb[6]=bytes[len-3]; sb[7]=bytes[len-2];
            let u64_sz = u64::from_le_bytes(sb) as usize;
            if u64_sz <= len.saturating_sub(9) { u64_sz }
            else {
                let old = bytes[len-1] as usize + (bytes[len-2] as usize)*256 + (bytes[len-3] as usize)*65536;
                if old <= len { old } else { return Err("size exceeds image".to_string()); }
            }
        } else { bytes[len-1] as usize + (bytes[len-2] as usize)*256 + (bytes[len-3] as usize)*65536 };
        if size > len { return Err("size exceeds image".to_string()); }

        let mut data = bytes[..size].to_vec();
        let version_byte = bytes[len - 1];
        let has_encryption = version_byte == 0x01;

        if let Some(ref mut key) = key_opt {
            key.encrypt(&mut data);
            // Verify CRC32 if encrypted
            if has_encryption && data.len() >= 4 {
                let stored_crc = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                let computed_crc = crc32fast::hash(&data[4..]);
                if stored_crc != computed_crc {
                    return Err("密钥错误，请检查十六进制密钥".to_string());
                }
                data = data[4..].to_vec(); // strip CRC
            }
        } else if has_encryption {
            return Err("此文件已加密，请提供十六进制密钥".to_string());
        }
        if is_cancelled() { return Err("cancelled".to_string()); }
        let _ = app2.emit("decode-progress", json!({ "percent": 50 }));
        Ok(data)
    }).await.map_err(|e| e.to_string())??;

    // Phase 2: write output with smooth progress (50 → 100%)
    let app3 = app.clone();
    let out2 = output.clone();
    tokio::task::spawn_blocking(move || {
        write_file_chunked(&out2, &data, |pct| {
            let p = 50 + pct / 2;
            let _ = app3.emit("decode-progress", json!({ "percent": p }));
        })
    }).await.map_err(|e| e.to_string())??;

    let _ = app.emit("decode-progress", json!({ "percent": 100 }));
    Ok(output.to_string_lossy().to_string())
}

// ── Chunked encode ──

#[tauri::command]
async fn encode_chunked(
    app: AppHandle,
    input_path: String,
    out_dir: String,
    hex_key: Option<String>,
    width: u32,
    square: bool,
    banner: String,
    chunk_size_mb: u32,
) -> Result<Vec<String>, String> {
    let app2 = app.clone();
    let input = PathBuf::from(&input_path);
    let out = PathBuf::from(&out_dir);

    let mut key_opt = if let Some(ref hk) = hex_key {
        Some(init_rc4(hk)?)
    } else { None };

    let out2 = out.clone();
    let banner2 = banner.clone();

    tokio::task::spawn_blocking(move || {
        if is_cancelled() { return Err("cancelled".to_string()); }
        let _ = app2.emit("encode-progress", json!({ "percent": 5, "msg": "正在分片..." }));

        let paths = split_encode_file(
            &input, &out2, &mut key_opt, width, square, &banner2,
            (chunk_size_mb as u64).max(1) * 1024 * 1024,
            |done, total| {
                let file_pct = done as u32 * 100 / total;
                let pct = 5 + (file_pct * 90 / 100);
                let _ = app2.emit("encode-progress", json!({
                    "percent": pct,
                    "chunk": format!("{}/{}", done, total)
                }));
            },
        )?;

        let result_vec: Vec<String> = paths.iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();

        if is_cancelled() {
            for p in &paths { let _ = std::fs::remove_file(p); }
            return Err("cancelled".to_string());
        }
        let _ = app2.emit("encode-progress", json!({ "percent": 100 }));
        Ok(result_vec)
    }).await.map_err(|e| e.to_string())?
}

// ── Chunked decode ──

#[tauri::command]
async fn decode_chunks(
    app: AppHandle,
    first_png: String,
    output_path: String,
    hex_key: Option<String>,
) -> Result<String, String> {
    let app2 = app.clone();
    let first = PathBuf::from(&first_png);
    let output = PathBuf::from(&output_path);

    let mut key_opt = if let Some(ref hk) = hex_key {
        Some(init_rc4(hk)?)
    } else { None };

    tokio::task::spawn_blocking(move || {
        if is_cancelled() { return Err("cancelled".to_string()); }

        let _ = app2.emit("decode-progress", json!({ "percent": 5, "msg": "发现分片..." }));
        let chunks = discover_chunks(&first)?;

        if chunks.is_empty() {
            return Err("no s2png chunks found".to_string());
        }

        let _ = app2.emit("decode-progress", json!({
            "percent": 10,
            "msg": format!("共 {} 个分片", chunks.len())
        }));

        merge_decode_chunks(&chunks, &output, &mut key_opt, |done, total| {
            let pct = 10 + (done as u32 * 90 / total);
            let _ = app2.emit("decode-progress", json!({ "percent": pct }));
        })?;

        if is_cancelled() {
            let _ = std::fs::remove_file(&output);
            return Err("cancelled".to_string());
        }

        let _ = app2.emit("decode-progress", json!({ "percent": 100 }));
        Ok(output.to_string_lossy().to_string())
    }).await.map_err(|e| e.to_string())?
}

// ── Info commands ──

#[tauri::command]
fn file_size(path: String) -> Result<u64, String> {
    Ok(std::fs::metadata(&path).map_err(|e| e.to_string())?.len())
}

#[tauri::command]
fn discover_chunk_info(first_png: String) -> Result<serde_json::Value, String> {
    let chunks = discover_chunks(&PathBuf::from(&first_png))?;
    let paths: Vec<String> = chunks.iter().map(|p| p.to_string_lossy().to_string()).collect();
    Ok(json!({ "count": paths.len(), "paths": paths }))
}

// ── Batch operations (keep existing, using buffer_to_png internally) ──

#[tauri::command]
async fn batch_encode(
    app: AppHandle,
    src_dir: String,
    out_dir: String,
    hex_key: Option<String>,
    width: u32,
    square: bool,
    banner: String,
) -> Result<String, String> {
    let src = PathBuf::from(&src_dir);
    let out = PathBuf::from(&out_dir);
    if !src.is_dir() { return Err("source is not a directory".to_string()); }

    let mut files: Vec<PathBuf> = Vec::new();
    for entry in walkdir::WalkDir::new(&src).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            let ext = entry.path().extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if ext != "png" { files.push(entry.path().to_path_buf()); }
        }
    }

    let total = files.len();
    let mut results = Vec::new();
    let mut key_opt = if let Some(ref hk) = hex_key { Some(init_rc4(hk)?) } else { None };

    for (i, file) in files.iter().enumerate() {
        if is_cancelled() { results.push(format!("[FAIL]{} - cancelled", file.display())); break; }
        let _ = app.emit("batch-file-progress", json!({ "done": i, "total": total }));
        let _ = app.emit("batch-byte-progress", json!({ "percent": 0 }));

        let rel = file.strip_prefix(&src).unwrap_or(file);
        let mut out_path = out.join(rel);
        out_path.set_extension(format!("{}.png", out_path.extension().and_then(|s| s.to_str()).unwrap_or("")));
        if let Some(p) = out_path.parent() { let _ = std::fs::create_dir_all(p); }

        let _ = app.emit("batch-byte-progress", json!({ "percent": 30 }));

        match file_to_png(file, &out_path, &mut key_opt, width, square, &banner) {
            Ok(()) => {
                let _ = app.emit("batch-byte-progress", json!({ "percent": 100 }));
                results.push(format!("[OK]{}", file.display()));
            }
            Err(e) => { results.push(format!("[FAIL]{} - {}", file.display(), e)); }
        }
        if let Some(ref hk) = hex_key { key_opt = Some(init_rc4(hk)?); }
    }

    if !is_cancelled() { let _ = app.emit("batch-file-progress", json!({ "done": total, "total": total })); }
    Ok(results.join("\n"))
}

#[tauri::command]
async fn batch_decode(
    app: AppHandle,
    src_dir: String,
    out_dir: String,
    hex_key: Option<String>,
) -> Result<String, String> {
    let src = PathBuf::from(&src_dir);
    let out = PathBuf::from(&out_dir);
    if !src.is_dir() { return Err("source is not a directory".to_string()); }

    let mut files: Vec<PathBuf> = Vec::new();
    for entry in walkdir::WalkDir::new(&src).into_iter().filter_map(|e| e.ok()) {
        if entry.file_type().is_file() {
            let ext = entry.path().extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if ext == "png" { files.push(entry.path().to_path_buf()); }
        }
    }

    let total = files.len();
    let mut results = Vec::new();
    let mut key_opt = if let Some(ref hk) = hex_key { Some(init_rc4(hk)?) } else { None };

    for (i, file) in files.iter().enumerate() {
        if is_cancelled() { results.push(format!("[FAIL]{} - cancelled", file.display())); break; }
        let _ = app.emit("batch-file-progress", json!({ "done": i, "total": total }));
        let _ = app.emit("batch-byte-progress", json!({ "percent": 0 }));

        let rel = file.strip_prefix(&src).unwrap_or(file);
        let out_path = out.join(rel).with_extension("");
        if let Some(p) = out_path.parent() { let _ = std::fs::create_dir_all(p); }

        let _ = app.emit("batch-byte-progress", json!({ "percent": 30 }));

        match png_to_file(file, &out_path, &mut key_opt) {
            Ok(()) => {
                let _ = app.emit("batch-byte-progress", json!({ "percent": 100 }));
                results.push(format!("[OK]{}", file.display()));
            }
            Err(e) => { results.push(format!("[FAIL]{} - {}", file.display(), e)); }
        }
        if let Some(ref hk) = hex_key { key_opt = Some(init_rc4(hk)?); }
    }

    if !is_cancelled() { let _ = app.emit("batch-file-progress", json!({ "done": total, "total": total })); }
    Ok(results.join("\n"))
}

// ── File Utilities ──

#[tauri::command]
fn list_files(dir: String) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.path().is_file() {
            files.push(entry.path().to_string_lossy().to_string());
        }
    }
    Ok(files)
}

#[tauri::command]
fn delete_file(path: String) -> Result<(), String> { std::fs::remove_file(&path).map_err(|e| e.to_string()) }

#[tauri::command]
fn copy_file(src: String, dst: String) -> Result<(), String> {
    std::fs::copy(&src, &dst).map_err(|e| e.to_string())?; Ok(())
}

#[tauri::command]
fn detect_file_type_from_path(path: String) -> Result<String, String> {
    let mut file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 64];
    let n = file.read(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(n);
    Ok(detect_magic(&buf).to_string())
}

fn detect_magic(data: &[u8]) -> &'static str {
    if data.len() < 4 { return ""; }
    if &data[0..4] == b"\x89PNG" { return "png"; }
    if data[0..2] == [0xFF, 0xD8] { return "jpg"; }
    if &data[0..4] == b"GIF8" { return "gif"; }
    if &data[0..4] == b"RIFF" && data.len() >= 12 && &data[8..12] == b"WEBP" { return "webp"; }
    if data[0..2] == [0x42, 0x4D] { return "bmp"; }
    if &data[0..4] == b"PK\x03\x04" {
        let s = String::from_utf8_lossy(&data[0..32.min(data.len())]);
        if s.contains("xl/") { return "xlsx"; }
        if s.contains("word/") { return "docx"; }
        return "zip";
    }
    if data[0..3] == [0x1F, 0x8B, 0x08] { return "gz"; }
    if data[0..3] == [b'B', b'Z', b'h'] { return "bz2"; }
    if &data[0..6] == b"Rar!\x1A\x07" { return "rar"; }
    if &data[0..6] == b"7z\xBC\xAF\x27\x1C" { return "7z"; }
    if &data[0..4] == b"%PDF" { return "pdf"; }
    if &data[0..4] == b"fLaC" { return "flac"; }
    if data[0..3] == [b'I', b'D', b'3'] { return "mp3"; }
    if data[0..2] == [0xFF, 0xFB] || data[0..2] == [0xFF, 0xE0] || data[0..2] == [0xFF, 0xE2] { return "mp3"; }
    if &data[0..4] == b"RIFF" && data.len() >= 12 && &data[8..12] == b"WAVE" { return "wav"; }
    if data.len() >= 12 && &data[4..8] == b"ftyp" { return "mp4"; }
    if data[0..2] == [b'M', b'Z'] { return "exe"; }
    if &data[0..4] == b"\x7FELF" { return "elf"; }
    if &data[0..4] == b"<htm" || &data[0..4] == b"<!DO" { return "html"; }
    if &data[0..4] == b"<?xm" { return "xml"; }
    if &data[0..6] == b"SQLite" { return "db"; }
    ""
}

// ── App Entry ──

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            let window = app.get_webview_window("main")
                .expect("no main window");
            #[cfg(target_os = "windows")]
            {
                // Dark acrylic: blends well with dark mode, most compatible blur effect
                let _ = window_vibrancy::apply_acrylic(&window, Some((18, 18, 18, 64)));
            }
            #[cfg(target_os = "macos")]
            let _ = window_vibrancy::apply_vibrancy(
                &window,
                window_vibrancy::NSVisualEffectMaterial::HudWindow,
            );
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            minimize_window, toggle_maximize_window, close_app_window,
            cancel_operation, reset_cancel_flag,
            encode_file_stream, decode_file_stream,
            encode_chunked, decode_chunks,
            batch_encode, batch_decode,
            file_size, discover_chunk_info, list_files,
            delete_file, copy_file, detect_file_type_from_path,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
