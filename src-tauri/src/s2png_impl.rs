/// s2png encode/decode implementation
/// Extended format: 8-byte u64 size field, chunking for files >100 MB.
use image;
use image::codecs::png;
use image::ImageEncoder;
use s2png::font;
use s2png::rc4::Key;

use std::fs;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

// ── Constants ──

/// Max file size: ~256 TB (8-byte size field); practical limit set by chunk threshold.
pub const MAX_FILE_SIZE: u64 = (1u64 << 48) - 1;
pub const MAX_IMAGE_WIDTH: u32 = 0xFFFF;          // 65,535
pub const DEFAULT_WIDTH: u32 = 600;
pub const BANNER_HEIGHT: u32 = 8;
pub const RC4_DROP: usize = 3072;
/// Chunk size for splitting large files (100 MB).
pub const CHUNK_SIZE: u64 = 100 * 1024 * 1024;

// ── RC4 ──

pub fn init_rc4(hex_key: &str) -> Result<Key, String> {
    let seed = Key::scan_hex_key(hex_key)
        .ok_or_else(|| "hex key is not a valid hexadecimal string".to_string())?;
    if seed.is_empty() {
        return Err("hex key is empty".to_string());
    }
    let mut key = Key::new(&seed);
    key.drop(RC4_DROP);
    Ok(key)
}

// ── Font drawing ──

fn draw_char(
    img: &mut image::RgbImage,
    x: u32,
    y: u32,
    ch: u8,
    pixel: image::Rgb<u8>,
) {
    for xo in 0..5u32 {
        for yo in 0..8u32 {
            let px = x + xo;
            let py = y + yo;
            if px < img.width() && py < img.height() {
                if font::TINY[ch as usize][(yo * 5 + xo) as usize] != 0 {
                    img.put_pixel(px, py, pixel);
                }
            }
        }
    }
}

// ── File helpers ──

pub fn is_png_file<P: AsRef<Path>>(path: P) -> std::io::Result<bool> {
    let png_sign: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    let mut buf = [0u8; 8];
    let mut file = File::open(path)?;
    file.read_exact(&mut buf)?;
    Ok(buf == png_sign)
}

/// Read a file into a Vec<u8>, calling `on_progress(percent)` only when
/// the percentage changes by at least 1 (max ~100 callbacks total).
pub fn read_file_chunked(
    path: &Path,
    mut on_progress: impl FnMut(u32),
) -> Result<Vec<u8>, String> {
    let file = File::open(path)
        .map_err(|e| format!("can't open input file '{}': {}", path.display(), e))?;
    let total = file.metadata()
        .map_err(|e| format!("can't read metadata: {}", e))?;
    let total_len = total.len();

    let mut reader = BufReader::with_capacity(1024 * 1024, file);
    let mut buffer = Vec::with_capacity(total_len as usize);
    let mut buf = [0u8; 65536];
    let mut last_pct: i32 = -1;

    loop {
        let n = reader.read(&mut buf)
            .map_err(|e| format!("read error: {}", e))?;
        if n == 0 { break; }
        buffer.extend_from_slice(&buf[..n]);
        if total_len > 0 {
            let pct = ((buffer.len() as u64 * 100 / total_len) as i32).min(99);
            if pct > last_pct {
                on_progress(pct as u32);
                last_pct = pct;
            }
        }
    }
    on_progress(100);
    Ok(buffer)
}

/// Write bytes to file, calling `on_progress(percent)` only on ≥1% changes.
pub fn write_file_chunked(
    path: &Path,
    data: &[u8],
    mut on_progress: impl FnMut(u32),
) -> Result<(), String> {
    let file = File::create(path)
        .map_err(|e| format!("can't create output file '{}': {}", path.display(), e))?;
    let mut writer = BufWriter::with_capacity(1024 * 1024, file);
    let total = data.len() as u64;
    let mut written: u64 = 0;
    let chunk = 65536usize;
    let mut last_pct: i32 = -1;

    for slice in data.chunks(chunk) {
        writer.write_all(slice)
            .map_err(|e| format!("write error: {}", e))?;
        written += slice.len() as u64;
        if total > 0 {
            let pct = ((written * 100 / total) as i32).min(99);
            if pct > last_pct {
                on_progress(pct as u32);
                last_pct = pct;
            }
        }
    }
    writer.flush().map_err(|e| format!("flush error: {}", e))?;
    on_progress(100);
    Ok(())
}

// ── Core: data → PNG ──

/// Encode raw bytes into a PNG image.
/// `key_opt` is consumed and replaced with a fresh key for encryption.
pub fn buffer_to_png(
    data: &[u8],
    output: &Path,
    key_opt: &mut Option<Key>,
    width: u32,
    square: bool,
    banner: &str,
) -> Result<(), String> {
    let original_len = data.len() as u64;

    if original_len > MAX_FILE_SIZE {
        return Err(format!("file too large to encode (over {} bytes)", MAX_FILE_SIZE));
    }

    let mut buffer = data.to_vec();
    let has_key = key_opt.is_some();
    let version_byte: u8;

    // Optional RC4 encryption + CRC32
    if let Some(ref mut key) = key_opt {
        // Prepend CRC32 of original data, then encrypt everything
        let crc = crc32fast::hash(&buffer);
        let mut crc_bytes = crc.to_le_bytes().to_vec();
        crc_bytes.append(&mut buffer);
        key.encrypt(&mut crc_bytes);
        buffer = crc_bytes;
        version_byte = 0x01; // new format with CRC
    } else {
        version_byte = 0x00; // old format / no CRC
    }

    // Calculate image dimensions (use buffer len which includes CRC if present)
    let buf_len = buffer.len() as u64;
    let buf_len_u32 = buffer.len() as u32;
    let banner_height = if banner.is_empty() { 0 } else { BANNER_HEIGHT };

    let mut image_width = if square {
        let h = banner_height as f64;
        let d = (4.0 * (buf_len as f64) / 3.0 + h * h).sqrt();
        (0.5 * d + h).ceil() as u32
    } else {
        width
    };

    let mut image_height = ((buf_len as f64) / (image_width as f64) / 3.0).ceil() as u32
        + banner_height;

    // Ensure enough room for 3-pixel size footer
    if image_width < 3 { image_width = 3; }
    let needed_bytes = buf_len_u32.saturating_add(9);
    let available = image_width.saturating_mul(image_height.saturating_sub(banner_height)).saturating_mul(3);
    if available < needed_bytes {
        let extra = ((needed_bytes - available) as f64 / 3.0).ceil() as u32;
        image_width += extra;
        image_height = ((buf_len as f64) / (image_width as f64) / 3.0).ceil() as u32 + banner_height;
    }

    if image_width == 0 || image_width > MAX_IMAGE_WIDTH {
        return Err(format!("invalid image width; must be 1..{}", MAX_IMAGE_WIDTH));
    }
    if image_height == 0 {
        return Err("can't encode empty file with no banner".to_string());
    }

/// Single-PNG size limit: width × height × 3 must fit in u32 (image crate constraint).
pub const SINGLE_PNG_LIMIT: u64 = 4_000_000_000; // ~3.7 GB, safe margin below u32::MAX

// ... (RC4_DROP不变)

    // Pad buffer to fill image — use u64 to avoid overflow
    let total_bytes = image_width as u64 * image_height as u64 * 3;
    if total_bytes > u32::MAX as u64 {
        return Err(format!(
            "单个PNG无法容纳此文件（需 {} 字节，上限 {} 字节）。请勾选拆分为分片。",
            total_bytes, u32::MAX
        ));
    }
    buffer.resize(total_bytes as usize, 0);
    let mut img = image::RgbImage::from_raw(image_width, image_height, buffer)
        .ok_or_else(|| "failed to create image from buffer".to_string())?;

    // Banner
    if banner_height > 0 {
        if !banner.is_ascii() {
            return Err("banner contains non-ASCII characters".to_string());
        }
        for x in 0..image_width {
            for y in (image_height - banner_height)..image_height {
                img.put_pixel(x, y, image::Rgb([255, 255, 255]));
            }
        }
        let mut x = 5u32;
        for ch in banner.bytes() {
            draw_char(&mut img, x, image_height - banner_height, ch, image::Rgb([0, 0, 0]));
            x += 5;
        }
    }

    // Encode size: 8-byte u64 LE in bottom-right 3 pixels.
    // Byte 8 is version marker: 0x00 = no CRC, 0x01 = CRC32 present
    let size_bytes = buf_len.to_le_bytes();
    img.put_pixel(image_width - 3, image_height - 1, image::Rgb([size_bytes[0], size_bytes[1], size_bytes[2]]));
    img.put_pixel(image_width - 2, image_height - 1, image::Rgb([size_bytes[3], size_bytes[4], size_bytes[5]]));
    img.put_pixel(image_width - 1, image_height - 1, image::Rgb([size_bytes[6], size_bytes[7], version_byte]));

    // Write PNG
    let out_file = File::create(output)
        .map_err(|e| format!("can't create output file '{}': {}", output.display(), e))?;

    let encoder = png::PngEncoder::new_with_quality(
        out_file,
        png::CompressionType::Fast,
        png::FilterType::NoFilter,
    );
    encoder
        .write_image(img.as_raw(), image_width, image_height, image::ColorType::Rgb8.into())
        .map_err(|e| format!("can't write image: {}", e))?;

    Ok(())
}

// ── Legacy wrapper (file → PNG) ──

pub fn file_to_png<P: AsRef<Path>, Q: AsRef<Path>>(
    input: P,
    output: Q,
    key_opt: &mut Option<Key>,
    width: u32,
    square: bool,
    banner: &str,
) -> Result<(), String> {
    let data = read_file_chunked(input.as_ref(), |_| {})?;
    buffer_to_png(&data, output.as_ref(), key_opt, width, square, banner)
}

// ── Core: PNG → data ──

/// Decode a PNG to raw bytes.
pub fn png_to_buffer(
    input: &Path,
    key_opt: &mut Option<Key>,
) -> Result<Vec<u8>, String> {
    let mut reader = image::ImageReader::open(input)
        .map_err(|e| format!("can't open input file '{}': {}", input.display(), e))?;
    reader.set_format(image::ImageFormat::Png);
    let img = reader.decode()
        .map_err(|e| format!("can't decode '{}' as PNG: {}", input.display(), e))?;

    match img.color() {
        image::ColorType::Rgb8 | image::ColorType::Rgba8 => {}
        _ => return Err("image not RGB or RGBA".to_string()),
    }

    let bytes = img.into_rgb8().into_raw();
    let len = bytes.len();

    // Extract file size — new 8-byte format with old 3-byte fallback
    let size = if len >= 9 {
        let mut sb = [0u8; 8];
        sb[0] = bytes[len - 9]; sb[1] = bytes[len - 8]; sb[2] = bytes[len - 7];
        sb[3] = bytes[len - 6]; sb[4] = bytes[len - 5]; sb[5] = bytes[len - 4];
        sb[6] = bytes[len - 3]; sb[7] = bytes[len - 2];
        let u64_sz = u64::from_le_bytes(sb) as usize;
        if u64_sz <= len.saturating_sub(9) { u64_sz }
        else {
            let old_sz = bytes[len-1] as usize + (bytes[len-2] as usize) * 0x100 + (bytes[len-3] as usize) * 0x10000;
            if old_sz <= len { old_sz } else { return Err("encoded data size exceeds image size".to_string()); }
        }
    } else if len >= 3 {
        bytes[len-1] as usize + (bytes[len-2] as usize) * 0x100 + (bytes[len-3] as usize) * 0x10000
    } else {
        return Err("image too small to contain size footer".to_string());
    };
    if size > len { return Err("encoded data size exceeds image size".to_string()); }

    let mut data = bytes[..size].to_vec();
    let version_byte = bytes[len - 1];
    let has_encryption = version_byte == 0x01;

    if let Some(ref mut key) = key_opt {
        key.encrypt(&mut data);
        if has_encryption && data.len() >= 4 {
            let stored_crc = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
            let computed_crc = crc32fast::hash(&data[4..]);
            if stored_crc != computed_crc {
                return Err("密钥错误，请检查十六进制密钥".to_string());
            }
            data = data[4..].to_vec();
        }
    } else if has_encryption {
        return Err("此文件已加密，请提供十六进制密钥".to_string());
    }
    Ok(data)
}

// ── Legacy wrapper (PNG → file) ──

pub fn png_to_file<P: AsRef<Path>, Q: AsRef<Path>>(
    input: P,
    output: Q,
    key_opt: &mut Option<Key>,
) -> Result<(), String> {
    let data = png_to_buffer(input.as_ref(), key_opt)?;
    let mut f = File::create(output.as_ref())
        .map_err(|e| format!("can't create output file '{}': {}", output.as_ref().display(), e))?;
    f.write_all(&data).map_err(|e| format!("write error: {}", e))?;
    Ok(())
}

// ── Chunking: split large file into multiple PNGs ──

/// Manifest written alongside chunk PNGs.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct ChunkManifest {
    pub original_name: String,
    pub original_size: u64,
    pub chunk_count: u32,
    pub chunk_size: u64,
}

/// Split-encode a large file.  Returns list of output PNG paths.
pub fn split_encode_file(
    input: &Path,
    out_dir: &Path,
    key_opt: &mut Option<Key>,
    width: u32,
    square: bool,
    banner: &str,
    chunk_size: u64,
    on_chunk: impl Fn(u32, u32),       // (current, total)
) -> Result<Vec<PathBuf>, String> {
    // Ensure output directory exists
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("can't create output directory '{}': {}", out_dir.display(), e))?;

    let meta = fs::metadata(input)
        .map_err(|e| format!("can't read metadata: {}", e))?;
    let total = meta.len();
    let chunk_count = ((total + chunk_size - 1) / chunk_size).max(1) as u32;

    let stem = input.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = input.extension()
        .and_then(|s| s.to_str())
        .map(|e| format!(".{}", e))
        .unwrap_or_default();

    let base_name = format!("{}{}", stem, ext);
    let mut outputs = Vec::with_capacity(chunk_count as usize);

    // Manifest
    let manifest = ChunkManifest {
        original_name: input.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string(),
        original_size: total,
        chunk_count,
        chunk_size,
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("manifest serialization error: {}", e))?;
    let manifest_path = out_dir.join(format!("{}.s2png.json", base_name));
    fs::write(&manifest_path, &manifest_json)
        .map_err(|e| format!("can't write manifest: {}", e))?;

    // Read and encode chunk by chunk
    let mut in_file = BufReader::with_capacity(chunk_size as usize, File::open(input)
        .map_err(|e| format!("can't open input: {}", e))?);

    for i in 0..chunk_count {
        on_chunk(i + 1, chunk_count);

        let mut chunk_buf = vec![0u8; chunk_size as usize];
        let mut read_total = 0usize;
        while read_total < chunk_size as usize {
            let n = in_file.read(&mut chunk_buf[read_total..])
                .map_err(|e| format!("read error on chunk {}: {}", i, e))?;
            if n == 0 { break; }
            read_total += n;
        }
        chunk_buf.truncate(read_total);

        let png_name = format!("{}.s2png.{:04}.png", base_name, i);
        let png_path = out_dir.join(&png_name);
        outputs.push(png_path.clone());

        buffer_to_png(&chunk_buf, &png_path, key_opt, width, square, banner)?;

        // Re-init key if needed
        if key_opt.is_some() {
            // RC4 state progressed; ok for next chunk since it's a stream cipher continuation
            // But we want each chunk to be independently decryptable, so DON'T re-init.
            // The key state continues — this means decryption must also be sequential.
        }
    }

    Ok(outputs)
}

/// Discover all chunk PNGs given one chunk path.  Returns sorted list.
/// Falls back to reading the `.s2png.json` manifest if prefix scan finds nothing.
pub fn discover_chunks(first_png: &Path) -> Result<Vec<PathBuf>, String> {
    let dir = first_png.parent().unwrap_or_else(|| Path::new("."));
    let fname = first_png.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid path".to_string())?;

    // Try prefix-based discovery first
    let mut chunks: Vec<(u32, PathBuf)> = Vec::new();
    if let Some(pos) = fname.rfind(".s2png.") {
        let prefix = &fname[..pos + 8]; // include ".s2png."
        for entry in fs::read_dir(dir).map_err(|e| format!("can't read directory: {}", e))? {
            let entry = entry.map_err(|e| format!("dir entry error: {}", e))?;
            let p = entry.path();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(prefix) && name.ends_with(".png") {
                    let mid = &name[prefix.len()..name.len()-4];
                    if mid.len() == 4 {
                        if let Ok(idx) = mid.parse::<u32>() {
                            chunks.push((idx, p));
                        }
                    }
                }
            }
        }
    }

    if !chunks.is_empty() {
        chunks.sort_by_key(|(i, _)| *i);
        return Ok(chunks.into_iter().map(|(_, p)| p).collect());
    }

    // Fallback: look for .s2png.json manifest
    let manifest_path = if fname.ends_with(".png") {
        // Try to derive manifest name: "file.dat.s2png.0000.png" → "file.dat.s2png.json"
        let base = &fname[..fname.len()-4]; // strip .png
        if let Some(dot_pos) = base.rfind(".s2png.") {
            dir.join(format!("{}.s2png.json", &base[..dot_pos]))
        } else {
            // Simple PNG: try "file.png" → "file.s2png.json"
            dir.join(format!("{}.s2png.json", &fname[..fname.len()-4]))
        }
    } else {
        dir.join(format!("{}.s2png.json", fname))
    };

    if manifest_path.exists() {
        let json_str = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("can't read manifest: {}", e))?;
        let manifest: ChunkManifest = serde_json::from_str(&json_str)
            .map_err(|e| format!("invalid manifest: {}", e))?;
        let base_name = Path::new(&manifest.original_name)
            .file_stem().and_then(|s| s.to_str()).unwrap_or("file");
        let ext = Path::new(&manifest.original_name)
            .extension().and_then(|s| s.to_str()).map(|e| format!(".{}", e)).unwrap_or_default();
        let base = format!("{}{}", base_name, ext);

        for i in 0..manifest.chunk_count {
            let png_name = format!("{}.s2png.{:04}.png", base, i);
            let png_path = dir.join(&png_name);
            if png_path.exists() {
                chunks.push((i, png_path));
            }
        }
        if !chunks.is_empty() {
            chunks.sort_by_key(|(i, _)| *i);
            return Ok(chunks.into_iter().map(|(_, p)| p).collect());
        }
    }

    Err(format!(
        "no s2png chunks found. Expected files like '{}.s2png.0000.png' or a '{}.s2png.json' manifest in {}",
        fname.replace(".png", ""),
        fname.replace(".png", ""),
        dir.display()
    ))
}

/// Merge-decode a set of chunk PNGs into a single output file.
pub fn merge_decode_chunks(
    png_paths: &[PathBuf],
    output: &Path,
    key_opt: &mut Option<Key>,
    on_chunk: impl Fn(u32, u32),
) -> Result<(), String> {
    let total = png_paths.len() as u32;
    let mut out_file = BufWriter::new(File::create(output)
        .map_err(|e| format!("can't create output: {}", e))?);

    for (i, path) in png_paths.iter().enumerate() {
        on_chunk(i as u32 + 1, total);
        let data = png_to_buffer(path, key_opt)?;
        out_file.write_all(&data)
            .map_err(|e| format!("write error on chunk {}: {}", i, e))?;
    }
    out_file.flush().map_err(|e| format!("flush error: {}", e))?;
    Ok(())
}

// ── Misc ──

pub fn orig_filename(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output")
        .to_string()
}
