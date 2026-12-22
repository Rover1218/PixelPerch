//! Minimal local Wi-Fi HTTP/1.1 server for receiving files and text from a phone.
//! Uses only `std::net` so no heavy async HTTP runtime is pulled in.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::News;
use super::qr_drop::QrMatrix;
use crate::events::{AppEvent, EventSender};
use crate::log;

/// Maximum size of a single uploaded file (200 MB).
pub const MAX_FILE_BYTES: u64 = 200 * 1024 * 1024;
/// Maximum size of a text drop (256 KB).
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
/// Stop the server automatically after 10 minutes of inactivity.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(600);
const POLL_INTERVAL: Duration = Duration::from_millis(500);
const COPY_BUF: usize = 64 * 1024;

/// Default destination folder for files received from a phone (`Downloads\PixelPerch`).
pub fn receive_dir() -> PathBuf {
    let base = crate::setup::install::known(&windows::Win32::UI::Shell::FOLDERID_Downloads)
        .unwrap_or_else(|| crate::config::data_dir().join("received"));
    base.join("PixelPerch")
}

/// Handle to a running drop server; dropping it requests shutdown.
pub struct DropServer {
    pub url: String,
    stop: Arc<AtomicBool>,
}

impl DropServer {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for DropServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts the local Wi-Fi drop server on a background thread.
pub fn start(dest_dir: PathBuf, tx: EventSender) -> Result<DropServer, String> {
    let ip = local_ip().ok_or_else(|| "No local Wi-Fi or LAN address found".to_string())?;
    start_on(IpAddr::V4(ip), dest_dir, tx)
}

fn start_on(bind_ip: IpAddr, dest_dir: PathBuf, tx: EventSender) -> Result<DropServer, String> {
    fs::create_dir_all(&dest_dir).map_err(|e| format!("Could not create folder: {e}"))?;
    let listener = TcpListener::bind((IpAddr::from([0, 0, 0, 0]), 0))
        .map_err(|e| format!("Could not open local port: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;

    let token = make_token();
    let url = format!("http://{bind_ip}:{port}/{token}/");
    let qr = QrMatrix::encode(&url)?;
    let stop = Arc::new(AtomicBool::new(false));
    let last_active = Arc::new(Mutex::new(Instant::now()));

    tx.send(AppEvent::Shelf(News::DropStarted { url: url.clone(), qr }));

    let stop_bg = stop.clone();
    let active_bg = last_active.clone();
    let token_bg = token.clone();
    let tx_bg = tx.clone();

    std::thread::Builder::new()
        .name("shelf-drop".into())
        .spawn(move || {
            loop {
                if stop_bg.load(Ordering::Relaxed) {
                    break;
                }
                if active_bg.lock().is_ok_and(|t| t.elapsed() >= IDLE_TIMEOUT) {
                    break;
                }
                match listener.accept() {
                    Ok((stream, _)) => {
                        if let Ok(mut t) = active_bg.lock() {
                            *t = Instant::now();
                        }
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                        let tok = token_bg.clone();
                        let dir = dest_dir.clone();
                        let tx_req = tx_bg.clone();
                        let active_req = active_bg.clone();
                        let _ = std::thread::Builder::new()
                            .name("shelf-drop-req".into())
                            .spawn(move || {
                                if let Err(e) = handle_client(stream, &tok, &dir, &tx_req, &active_req) {
                                    log::debug(&format!("shelf drop request: {e}"));
                                }
                            });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(POLL_INTERVAL);
                    }
                    Err(e) => {
                        log::debug(&format!("shelf drop accept failed: {e}"));
                        break;
                    }
                }
            }
            tx_bg.send(AppEvent::Shelf(News::DropStopped));
        })
        .map_err(|e| e.to_string())?;

    Ok(DropServer { url, stop })
}

/// Finds the PC's primary LAN IPv4 address using a non-sending UDP route probe.
fn local_ip() -> Option<std::net::Ipv4Addr> {
    for target in ["192.168.0.1:80", "10.0.0.1:80", "8.8.8.8:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(std::net::SocketAddr::V4(addr)) = sock.local_addr() {
                    let ip = *addr.ip();
                    if !ip.is_loopback() && !ip.is_unspecified() {
                        return Some(ip);
                    }
                }
            }
        }
    }
    None
}

/// Generates a 6-character random-looking session token from time + process id.
fn make_token() -> String {
    const ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let mut x = (nanos as u64) ^ (u64::from(std::process::id()).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut out = String::with_capacity(6);
    for _ in 0..6 {
        // SplitMix64 step
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        out.push(ALPHA[(z as usize) % ALPHA.len()] as char);
    }
    out
}

/// Strips directory separators and Windows-illegal filename characters.
pub fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "upload.bin".to_string()
    } else {
        trimmed.chars().take(180).collect()
    }
}

/// Returns a non-existing path in `dir`, appending ` (1)`, ` (2)`, etc. on collision.
pub fn unique_path(dir: &Path, filename: &str) -> PathBuf {
    let safe = sanitize_filename(filename);
    let candidate = dir.join(&safe);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(&safe);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 1..10_000 {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}-{}{ext}", make_token()))
}

fn handle_client(
    stream: TcpStream,
    token: &str,
    dest_dir: &Path,
    tx: &EventSender,
    active: &Arc<Mutex<Instant>>,
) -> Result<(), String> {
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut writer = stream;

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).map_err(|e| e.to_string())? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let mut content_length: u64 = 0;
    let mut content_type = String::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if key == "content-type" {
                content_type = val.to_string();
            }
        }
    }

    let base = format!("/{token}/");
    let upload_path = format!("/{token}/upload");
    let text_path = format!("/{token}/text");

    if let Ok(mut t) = active.lock() {
        *t = Instant::now();
    }

    match (method, path) {
        ("GET", p) if p == base || p == format!("/{token}") => {
            send_response(&mut writer, "200 OK", "text/html; charset=utf-8", MOBILE_HTML.as_bytes())
        }
        ("POST", p) if p == text_path => {
            if content_length as usize > MAX_TEXT_BYTES {
                return send_response(&mut writer, "413 Payload Too Large", "text/plain", b"Text is too large");
            }
            let mut body = vec![0u8; content_length as usize];
            reader.read_exact(&mut body).map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&body).trim().to_string();
            if !text.is_empty() {
                tx.send(AppEvent::Shelf(News::ReceivedText(text)));
            }
            send_response(&mut writer, "200 OK", "text/plain", b"ok")
        }
        ("POST", p) if p == upload_path => {
            if content_length == 0 || content_length > MAX_FILE_BYTES + 1024 * 1024 {
                return send_response(&mut writer, "413 Payload Too Large", "text/plain", b"File exceeds 200 MB limit");
            }
            let Some(boundary) = parse_boundary(&content_type) else {
                return send_response(&mut writer, "400 Bad Request", "text/plain", b"Missing multipart boundary");
            };
            match save_multipart(&mut reader.take(content_length), &boundary, dest_dir) {
                Ok(saved) if !saved.is_empty() => {
                    tx.send(AppEvent::Shelf(News::ReceivedFiles(saved)));
                    send_response(&mut writer, "200 OK", "text/plain", b"ok")
                }
                Ok(_) => send_response(&mut writer, "400 Bad Request", "text/plain", b"No file found"),
                Err(e) => {
                    log::debug(&format!("upload failed: {e}"));
                    send_response(&mut writer, "400 Bad Request", "text/plain", e.as_bytes())
                }
            }
        }
        _ if !path.starts_with(&base) => {
            send_response(&mut writer, "403 Forbidden", "text/plain", b"Forbidden")
        }
        _ => send_response(&mut writer, "404 Not Found", "text/plain", b"Not Found"),
    }
}

fn parse_boundary(content_type: &str) -> Option<String> {
    for part in content_type.split(';') {
        let p = part.trim();
        if let Some(b) = p.strip_prefix("boundary=") {
            return Some(b.trim_matches('"').to_string());
        }
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_filename(headers: &str) -> Option<String> {
    for line in headers.lines() {
        if line.to_ascii_lowercase().starts_with("content-disposition:") {
            if let Some(idx) = line.find("filename=\"") {
                let rest = &line[idx + 10..];
                if let Some(end) = rest.find('"') {
                    return Some(rest[..end].to_string());
                }
            }
        }
    }
    None
}

/// Streams a `multipart/form-data` body directly to disk files in `dest_dir`.
pub fn save_multipart<R: Read>(mut reader: R, boundary: &str, dest_dir: &Path) -> Result<Vec<String>, String> {
    let delim = format!("--{boundary}").into_bytes();
    let next_delim = format!("\r\n--{boundary}").into_bytes();
    let mut buf = Vec::with_capacity(COPY_BUF * 2);
    let mut chunk = [0u8; COPY_BUF];
    let mut saved = Vec::new();
    let mut eof = false;

    let refill = |r: &mut R, b: &mut Vec<u8>, c: &mut [u8], done: &mut bool| -> Result<usize, String> {
        if *done {
            return Ok(0);
        }
        let n = r.read(c).map_err(|e| e.to_string())?;
        if n == 0 {
            *done = true;
        } else {
            b.extend_from_slice(&c[..n]);
        }
        Ok(n)
    };

    // Seek to first boundary.
    loop {
        if let Some(pos) = find_subslice(&buf, &delim) {
            buf.drain(..pos + delim.len());
            break;
        }
        if eof || buf.len() > 64 * 1024 {
            return Err("Invalid multipart start".into());
        }
        refill(&mut reader, &mut buf, &mut chunk, &mut eof)?;
    }

    loop {
        while buf.len() < 4 && !eof {
            refill(&mut reader, &mut buf, &mut chunk, &mut eof)?;
        }
        if buf.starts_with(b"--") {
            break;
        }
        if buf.starts_with(b"\r\n") {
            buf.drain(..2);
        }
        // Read part headers up to \r\n\r\n.
        let hdr_end = loop {
            if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                break pos;
            }
            if eof || buf.len() > 64 * 1024 {
                return Ok(saved);
            }
            refill(&mut reader, &mut buf, &mut chunk, &mut eof)?;
        };
        let headers = String::from_utf8_lossy(&buf[..hdr_end]).into_owned();
        buf.drain(..hdr_end + 4);

        let filename = extract_filename(&headers).filter(|n| !n.is_empty());
        let mut out_file = match &filename {
            Some(name) => {
                let path = unique_path(dest_dir, name);
                let f = File::create(&path).map_err(|e| e.to_string())?;
                Some((path, f, 0u64))
            }
            None => None,
        };

        // Stream part body until next_delim.
        let keep_tail = next_delim.len();
        loop {
            if let Some(pos) = find_subslice(&buf, &next_delim) {
                let too_big = if let Some((_, f, written)) = out_file.as_mut() {
                    *written += pos as u64;
                    if *written > MAX_FILE_BYTES {
                        true
                    } else {
                        f.write_all(&buf[..pos]).map_err(|e| e.to_string())?;
                        false
                    }
                } else {
                    false
                };
                if too_big {
                    if let Some((path, f, _)) = out_file.take() {
                        drop(f);
                        let _ = fs::remove_file(path);
                    }
                    return Err("File exceeds 200 MB limit".into());
                }
                buf.drain(..pos + next_delim.len());
                break;
            }
            if buf.len() > keep_tail {
                let flush = buf.len() - keep_tail;
                let too_big = if let Some((_, f, written)) = out_file.as_mut() {
                    *written += flush as u64;
                    if *written > MAX_FILE_BYTES {
                        true
                    } else {
                        f.write_all(&buf[..flush]).map_err(|e| e.to_string())?;
                        false
                    }
                } else {
                    false
                };
                if too_big {
                    if let Some((path, f, _)) = out_file.take() {
                        drop(f);
                        let _ = fs::remove_file(path);
                    }
                    return Err("File exceeds 200 MB limit".into());
                }
                buf.drain(..flush);
            }
            if eof {
                break;
            }
            refill(&mut reader, &mut buf, &mut chunk, &mut eof)?;
        }

        if let Some((path, f, _)) = out_file {
            drop(f);
            saved.push(path.to_string_lossy().into_owned());
        }
    }

    Ok(saved)
}

fn send_response(w: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) -> Result<(), String> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    w.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
    w.write_all(body).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())
}

const MOBILE_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>PixelPerch Drop</title>
<style>
  :root { color-scheme: dark; }
  body { margin: 0; font-family: system-ui, -apple-system, sans-serif; background: #101114; color: #f4f5f7; padding: 20px; }
  .card { max-width: 440px; margin: 0 auto 16px; background: #1a1c22; border-radius: 18px; padding: 18px; border: 1px solid #2b2e38; }
  h1 { font-size: 20px; margin: 0 0 4px; }
  p { font-size: 13px; color: #a0a6b3; margin: 0 0 14px; }
  label.btn, button { display: block; width: 100%; box-sizing: border-box; text-align: center; background: #3b82f6; color: #fff; border: 0; border-radius: 12px; padding: 13px; font-size: 15px; font-weight: 600; cursor: pointer; }
  input[type=file] { display: none; }
  textarea { width: 100%; box-sizing: border-box; min-height: 92px; background: #12141a; color: #f4f5f7; border: 1px solid #303440; border-radius: 12px; padding: 11px; font-size: 14px; margin-bottom: 10px; resize: vertical; }
  #bar { height: 6px; background: #2b2e38; border-radius: 3px; overflow: hidden; margin-top: 12px; display: none; }
  #fill { height: 100%; width: 0%; background: #3b82f6; transition: width .1s; }
  #status { font-size: 13px; color: #b9c0cc; margin-top: 10px; min-height: 18px; }
</style>
</head>
<body>
  <div class="card">
    <h1>Send to PixelPerch</h1>
    <p>Files drop onto your PC's File Shelf over local Wi-Fi (max 200 MB).</p>
    <label class="btn" for="f">Choose files</label>
    <input id="f" type="file" multiple>
    <div id="bar"><div id="fill"></div></div>
    <div id="status"></div>
  </div>
  <div class="card">
    <p style="margin-bottom:8px;color:#f4f5f7;font-weight:600">Send text or link to clipboard</p>
    <textarea id="t" placeholder="Paste text or a URL..."></textarea>
    <button id="sendText">Send text</button>
  </div>
<script>
const status = document.getElementById('status');
const bar = document.getElementById('bar');
const fill = document.getElementById('fill');
document.getElementById('f').addEventListener('change', (e) => {
  const files = e.target.files;
  if (!files.length) return;
  const fd = new FormData();
  for (const f of files) fd.append('file', f, f.name);
  const xhr = new XMLHttpRequest();
  xhr.open('POST', 'upload');
  bar.style.display = 'block';
  fill.style.width = '0%';
  status.textContent = 'Uploading...';
  xhr.upload.onprogress = (ev) => {
    if (ev.lengthComputable) fill.style.width = Math.round(ev.loaded / ev.total * 100) + '%';
  };
  xhr.onload = () => {
    status.textContent = xhr.status === 200 ? 'Sent ' + files.length + ' file(s)!' : 'Error: ' + xhr.responseText;
    e.target.value = '';
  };
  xhr.onerror = () => { status.textContent = 'Upload failed.'; };
  xhr.send(fd);
});
document.getElementById('sendText').addEventListener('click', async () => {
  const t = document.getElementById('t');
  if (!t.value.trim()) return;
  status.textContent = 'Sending text...';
  try {
    const res = await fetch('text', { method: 'POST', body: t.value });
    status.textContent = res.ok ? 'Copied to PC clipboard!' : 'Error: ' + await res.text();
    if (res.ok) t.value = '';
  } catch {
    status.textContent = 'Failed to send text.';
  }
});
</script>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_unsafe_filenames() {
        assert_eq!(sanitize_filename("../../evil:file?.png"), "evil_file_.png");
        assert_eq!(sanitize_filename("..\\windows\\secret.txt"), "secret.txt");
        assert_eq!(sanitize_filename("..."), "upload.bin");
    }

    #[test]
    fn unique_path_appends_counter_on_collision() {
        let dir = std::env::temp_dir().join(format!("pp-drop-uniq-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let first = unique_path(&dir, "photo.jpg");
        assert_eq!(first.file_name().unwrap(), "photo.jpg");
        fs::write(&first, b"a").unwrap();
        let second = unique_path(&dir, "photo.jpg");
        assert_eq!(second.file_name().unwrap(), "photo (1).jpg");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn multipart_parser_streams_multiple_files() {
        let dir = std::env::temp_dir().join(format!("pp-drop-mp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let boundary = "BOUND";
        let body = concat!(
            "--BOUND\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n",
            "Content-Type: text/plain\r\n\r\n",
            "hello world\r\n",
            "--BOUND\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"b.bin\"\r\n",
            "Content-Type: application/octet-stream\r\n\r\n",
            "12345\r\n",
            "--BOUND--\r\n"
        );
        let saved = save_multipart(body.as_bytes(), boundary, &dir).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(fs::read(&saved[0]).unwrap(), b"hello world");
        assert_eq!(fs::read(&saved[1]).unwrap(), b"12345");
        let _ = fs::remove_dir_all(&dir);
    }
}
