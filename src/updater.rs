use chrono::{DateTime, Local};
use eframe::egui;
use std::fs::{self, File};
#[cfg(windows)]
use std::io::Read;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO_OWNER: &str = "tomohir0m";
pub const REPO_NAME: &str = "taskscope";
pub const RELEASES_PAGE_URL: &str = "https://github.com/tomohir0m/taskscope/releases";

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub title: String,
    pub body: String,
    pub html_url: String,
    pub download_url: String,
    pub asset_name: String,
    pub asset_size: u64,
    /// SHA-256 reported by GitHub for the asset (`digest: "sha256:..."`), lowercase hex.
    pub asset_sha256: Option<String>,
    /// Download URL of the release's `SHA256SUMS` asset, if attached.
    pub checksums_url: Option<String>,
}

/// Normalizes a hex SHA-256 string; returns `None` unless it is exactly 64 hex chars.
fn normalize_sha256(s: &str) -> Option<String> {
    let s = s.trim();
    let s = s.strip_prefix("sha256:").unwrap_or(s);
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(s.to_ascii_lowercase())
    } else {
        None
    }
}

/// Finds the hash for `asset_name` in `sha256sum`-style output (`<hex>  <name>` / `<hex> *<name>`).
pub fn parse_sha256sums(text: &str, asset_name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut it = line.trim().splitn(2, char::is_whitespace);
        let hash = it.next()?;
        let name = it.next()?.trim_start().trim_start_matches('*');
        if name.eq_ignore_ascii_case(asset_name) {
            normalize_sha256(hash)
        } else {
            None
        }
    })
}

/// Collects the expected SHA-256 for the release asset from every available source.
/// Fails if no source is available or if the sources disagree.
fn resolve_expected_sha256(info: &ReleaseInfo) -> Result<String, String> {
    let mut from_sums: Option<String> = None;
    if let Some(url) = &info.checksums_url {
        let mut raw = Vec::with_capacity(1024);
        win_http::stream_get(url, "Accept: application/octet-stream\r\n", &mut raw, |_, _| {})?;
        let text = String::from_utf8_lossy(&raw);
        from_sums = Some(parse_sha256sums(&text, &info.asset_name).ok_or_else(|| {
            format!("SHA256SUMS has no entry for {}", info.asset_name)
        })?);
    }
    match (&info.asset_sha256, from_sums) {
        (Some(a), Some(b)) if *a != b => {
            Err("Checksum sources disagree (GitHub digest vs SHA256SUMS); update aborted".into())
        }
        (Some(a), _) => Ok(a.clone()),
        (None, Some(b)) => Ok(b),
        (None, None) => Err(
            "No checksum published for this release; please download it manually from the Releases page"
                .into(),
        ),
    }
}

/// Writer adapter that feeds every byte written into a SHA-256 hasher.
struct HashingWriter<W: std::io::Write> {
    inner: W,
    hasher: sha2::Sha256,
}

impl<W: std::io::Write> std::io::Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Deletes the file or directory at the path when dropped (best effort).
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if self.0.is_dir() {
            let _ = fs::remove_dir_all(&self.0);
        } else if self.0.exists() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

#[derive(Debug, Clone)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate { checked_at: DateTime<Local> },
    Available(ReleaseInfo),
    Downloading {
        info: ReleaseInfo,
        downloaded: u64,
        total: u64,
    },
    Applying { version: String },
    Error(String),
}

pub struct UpdaterShared {
    pub status: UpdateStatus,
    pub should_exit: bool,
    pub last_checked_silent: bool,
}

impl UpdaterShared {
    pub fn new() -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            status: UpdateStatus::Idle,
            should_exit: false,
            last_checked_silent: false,
        }))
    }
}

/// If `exe` lives at `<Name>.app/Contents/MacOS/<bin>`, returns the `<Name>.app` bundle path.
pub fn enclosing_app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos_dir = exe.parent()?;
    let contents = macos_dir.parent()?;
    let bundle = contents.parent()?;
    let is_app = bundle
        .extension()
        .map(|e| e.eq_ignore_ascii_case("app"))
        .unwrap_or(false);
    if macos_dir.file_name()? == "MacOS" && contents.file_name()? == "Contents" && is_app {
        Some(bundle.to_path_buf())
    } else {
        None
    }
}

/// Removes leftover `taskscope.exe.old` / `.new` files (and a replaced `.app.old`
/// bundle on macOS) from a prior self-update.
pub fn cleanup_old_binary() {
    if let Ok(cur) = std::env::current_exe() {
        if let Some(bundle) = enclosing_app_bundle(&cur) {
            let old_bundle = PathBuf::from(format!("{}.old", bundle.display()));
            if old_bundle.is_dir() {
                let _ = fs::remove_dir_all(&old_bundle);
            }
        }
        let old = PathBuf::from(format!("{}.old", cur.display()));
        let new_tmp = PathBuf::from(format!("{}.new", cur.display()));
        if old.exists() {
            let _ = fs::remove_file(&old);
        }
        if new_tmp.exists() {
            let _ = fs::remove_file(&new_tmp);
        }
    }
}

pub fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+', ' ']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

#[allow(dead_code)]
fn parse_https_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "Only HTTPS URLs are supported".to_string())?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().unwrap_or(443)),
        None => (host_port, 443),
    };
    if host.is_empty() {
        return Err("Empty host in URL".into());
    }
    Ok((host.to_string(), port, path.to_string()))
}

#[cfg(windows)]
mod win_http {
    use super::parse_https_url;
    use std::ffi::c_void;
    use std::io::Write;

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;

    #[link(name = "winhttp")]
    extern "system" {
        fn WinHttpOpen(
            agent: *const u16,
            access_type: u32,
            proxy: *const u16,
            proxy_bypass: *const u16,
            flags: u32,
        ) -> *mut c_void;
        fn WinHttpSetTimeouts(
            handle: *mut c_void,
            resolve_ms: i32,
            connect_ms: i32,
            send_ms: i32,
            receive_ms: i32,
        ) -> i32;
        fn WinHttpConnect(
            session: *mut c_void,
            server: *const u16,
            port: u16,
            reserved: u32,
        ) -> *mut c_void;
        fn WinHttpOpenRequest(
            connect: *mut c_void,
            verb: *const u16,
            object_name: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept_types: *const *const u16,
            flags: u32,
        ) -> *mut c_void;
        fn WinHttpSendRequest(
            request: *mut c_void,
            headers: *const u16,
            headers_len: u32,
            optional: *const c_void,
            optional_len: u32,
            total_len: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: *mut c_void,
            info_level: u32,
            name: *const u16,
            buffer: *mut c_void,
            buffer_len: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpQueryDataAvailable(request: *mut c_void, avail: *mut u32) -> i32;
        fn WinHttpReadData(
            request: *mut c_void,
            buffer: *mut c_void,
            to_read: u32,
            read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_cmd: i32,
        ) -> isize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct HandleGuard(*mut c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    pub fn open_url(url: &str) {
        let op = to_wide("open");
        let target = to_wide(url);
        unsafe {
            ShellExecuteW(0, op.as_ptr(), target.as_ptr(), std::ptr::null(), std::ptr::null(), 1);
        }
    }

    pub fn stream_get<W: Write, F: FnMut(u64, u64)>(
        url: &str,
        extra_headers: &str,
        writer: &mut W,
        mut on_progress: F,
    ) -> Result<u64, String> {
        let (host, port, path) = parse_https_url(url)?;
        let agent = to_wide(&format!("Taskscope/{}", super::CURRENT_VERSION));
        let verb = to_wide("GET");
        let host_w = to_wide(&host);
        let path_w = to_wide(&path);
        let headers_w = to_wide(extra_headers);

        unsafe {
            let mut session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            );
            if session.is_null() {
                session = WinHttpOpen(
                    agent.as_ptr(),
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    std::ptr::null(),
                    std::ptr::null(),
                    0,
                );
            }
            if session.is_null() {
                return Err("WinHttpOpen failed".into());
            }
            let _session_guard = HandleGuard(session);
            WinHttpSetTimeouts(session, 8_000, 8_000, 15_000, 30_000);

            let connect = WinHttpConnect(session, host_w.as_ptr(), port, 0);
            if connect.is_null() {
                return Err(format!("Failed to connect to {}", host));
            }
            let _connect_guard = HandleGuard(connect);

            let request = WinHttpOpenRequest(
                connect,
                verb.as_ptr(),
                path_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            if request.is_null() {
                return Err("WinHttpOpenRequest failed".into());
            }
            let _req_guard = HandleGuard(request);

            let hdr_ptr = if extra_headers.is_empty() {
                std::ptr::null()
            } else {
                headers_w.as_ptr()
            };
            let hdr_len = if extra_headers.is_empty() {
                0
            } else {
                (headers_w.len() - 1) as u32
            };

            if WinHttpSendRequest(request, hdr_ptr, hdr_len, std::ptr::null(), 0, 0, 0) == 0 {
                return Err("Network request failed (offline or blocked)".into());
            }
            if WinHttpReceiveResponse(request, std::ptr::null_mut()) == 0 {
                return Err("No response from GitHub".into());
            }

            let mut status_code: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            if WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut status_code as *mut u32).cast(),
                &mut status_len,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err("Failed to read HTTP status".into());
            }
            if status_code != 200 {
                return Err(format!("GitHub returned HTTP {}", status_code));
            }

            let mut content_len: u32 = 0;
            let mut cl_size = std::mem::size_of::<u32>() as u32;
            let total_bytes = if WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
                std::ptr::null(),
                (&mut content_len as *mut u32).cast(),
                &mut cl_size,
                std::ptr::null_mut(),
            ) != 0
            {
                content_len as u64
            } else {
                0
            };

            let mut downloaded: u64 = 0;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let mut avail: u32 = 0;
                if WinHttpQueryDataAvailable(request, &mut avail) == 0 {
                    return Err("Connection interrupted while reading data".into());
                }
                if avail == 0 {
                    break;
                }
                let to_read = (avail as usize).min(buf.len()) as u32;
                let mut read: u32 = 0;
                if WinHttpReadData(request, buf.as_mut_ptr().cast(), to_read, &mut read) == 0 {
                    return Err("Failed while reading response stream".into());
                }
                if read == 0 {
                    break;
                }
                writer
                    .write_all(&buf[..read as usize])
                    .map_err(|e| format!("Write error: {}", e))?;
                downloaded += read as u64;
                on_progress(downloaded, total_bytes);
            }
            Ok(downloaded)
        }
    }
}

#[cfg(not(windows))]
mod win_http {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    pub fn open_url(url: &str) {
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("open").arg(url).spawn();
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = Command::new("xdg-open").arg(url).spawn();
        }
    }

    pub fn stream_get<W: Write, F: FnMut(u64, u64)>(
        url: &str,
        extra_headers: &str,
        writer: &mut W,
        mut on_progress: F,
    ) -> Result<u64, String> {
        let mut cmd = Command::new("curl");
        cmd.args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "180",
            "-A",
            &format!("Taskscope/{}", super::CURRENT_VERSION),
        ]);
        for line in extra_headers.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                cmd.args(["-H", trimmed]);
            }
        }
        cmd.arg(url).stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to invoke curl: {}", e))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to read curl stdout".to_string())?;

        let mut downloaded = 0u64;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = stdout
                .read(&mut buf)
                .map_err(|e| format!("Read error: {}", e))?;
            if n == 0 {
                break;
            }
            writer
                .write_all(&buf[..n])
                .map_err(|e| format!("Write error: {}", e))?;
            downloaded += n as u64;
            on_progress(downloaded, 0);
        }

        let status = child
            .wait()
            .map_err(|e| format!("curl wait failed: {}", e))?;
        if !status.success() {
            return Err(format!("Network request failed (curl exit {:?})", status.code()));
        }
        Ok(downloaded)
    }
}

#[cfg(not(windows))]
mod unix_install {
    use super::{enclosing_app_bundle, ReleaseInfo, RemoveOnDrop};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn set_executable(path: &Path) -> Result<(), String> {
        let mut perm = fs::metadata(path)
            .map_err(|e| format!("Cannot stat {}: {}", path.display(), e))?
            .permissions();
        perm.set_mode(perm.mode() | 0o755);
        fs::set_permissions(path, perm)
            .map_err(|e| format!("Cannot mark {} executable: {}", path.display(), e))
    }

    #[cfg(target_os = "macos")]
    fn extract_zip(zip: &Path, dest: &Path) -> Result<(), String> {
        // ditto ships with every macOS and, unlike unzip, preserves the symlinks,
        // extended attributes and code signature resources inside an .app bundle.
        let status = Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(zip)
            .arg(dest)
            .status()
            .map_err(|e| format!("Failed to run ditto: {}", e))?;
        if status.success() {
            Ok(())
        } else {
            Err("Failed to unpack macOS update archive".into())
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn extract_zip(zip: &Path, dest: &Path) -> Result<(), String> {
        let status = Command::new("unzip")
            .args(["-o", "-q"])
            .arg(zip)
            .arg("-d")
            .arg(dest)
            .status()
            .map_err(|e| format!("Failed to run unzip: {}", e))?;
        if status.success() {
            Ok(())
        } else {
            Err("Failed to unpack update archive".into())
        }
    }

    /// Moves `target` aside to `backup`, then moves `replacement` into `target`.
    /// Rolls back if the second step fails. Works for files and directories.
    fn swap_into_place(target: &Path, replacement: &Path, backup: &Path) -> Result<(), String> {
        if backup.is_dir() {
            let _ = fs::remove_dir_all(backup);
        } else if backup.exists() {
            let _ = fs::remove_file(backup);
        }
        fs::rename(target, backup)
            .map_err(|e| format!("Failed to stage old version: {}", e))?;
        if let Err(e) = fs::rename(replacement, target) {
            let _ = fs::rename(backup, target);
            return Err(format!("Failed to install new version: {}", e));
        }
        Ok(())
    }

    pub fn install(
        info: &ReleaseInfo,
        cur_exe: &Path,
        new_path: &Path,
        old_path: &Path,
    ) -> Result<(), String> {
        let bundle = enclosing_app_bundle(cur_exe);

        if !info.asset_name.to_lowercase().ends_with(".zip") {
            // Plain binary asset, downloaded next to the current one.
            set_executable(new_path)?;
            swap_into_place(cur_exe, new_path, old_path)?;
            Command::new(cur_exe)
                .spawn()
                .map_err(|e| format!("Updated, but failed to relaunch: {}", e))?;
            return Ok(());
        }

        // Stage beside the install location so the final swap is a same-volume rename.
        let install_dir = bundle
            .as_deref()
            .unwrap_or(cur_exe)
            .parent()
            .ok_or_else(|| "Cannot determine install folder".to_string())?
            .to_path_buf();
        let stage = install_dir.join(format!(".taskscope-update-{}", std::process::id()));
        let _ = fs::remove_dir_all(&stage);
        fs::create_dir_all(&stage).map_err(|e| {
            format!(
                "Cannot write to {} (move TASKSCOPE to a writable folder): {}",
                install_dir.display(),
                e
            )
        })?;
        let _stage_guard = RemoveOnDrop(stage.clone());
        extract_zip(new_path, &stage)?;

        let new_app = stage.join("TASKSCOPE.app");
        let new_app_bin = new_app.join("Contents/MacOS/taskscope");

        match bundle {
            Some(bundle) => {
                // Replace the whole bundle so its code signature stays consistent.
                if !new_app_bin.is_file() {
                    return Err("TASKSCOPE.app not found in update archive".into());
                }
                let old_bundle = PathBuf::from(format!("{}.old", bundle.display()));
                swap_into_place(&bundle, &new_app, &old_bundle)?;
                // This process keeps running from <bundle>.old until it exits;
                // cleanup_old_binary() removes it on the next launch.
                Command::new("/usr/bin/open")
                    .arg("-n")
                    .arg(&bundle)
                    .spawn()
                    .map_err(|e| format!("Updated, but failed to relaunch: {}", e))?;
            }
            None => {
                // Running as a bare binary (e.g. from target/ or ~/bin): take just the executable.
                let bin = [new_app_bin, stage.join("taskscope")]
                    .into_iter()
                    .find(|p| p.is_file())
                    .ok_or_else(|| "taskscope binary not found in update archive".to_string())?;
                set_executable(&bin)?;
                swap_into_place(cur_exe, &bin, old_path)?;
                Command::new(cur_exe)
                    .spawn()
                    .map_err(|e| format!("Updated, but failed to relaunch: {}", e))?;
            }
        }
        Ok(())
    }
}

pub fn open_releases_page() {
    win_http::open_url(RELEASES_PAGE_URL);
}

pub fn open_url(url: &str) {
    win_http::open_url(url);
}

pub fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let api_url = format!(
        "https://api.github.com/repos/{}/{}/releases/latest",
        REPO_OWNER, REPO_NAME
    );
    let mut raw = Vec::with_capacity(16 * 1024);
    win_http::stream_get(
        &api_url,
        "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
        &mut raw,
        |_, _| {},
    )?;
    let v: serde_json::Value =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid GitHub JSON: {}", e))?;

    let tag_name = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "Missing tag_name in release".to_string())?
        .to_string();
    let version = tag_name.trim_start_matches(['v', 'V']).to_string();
    let title = v
        .get("name")
        .and_then(|x| x.as_str())
        .unwrap_or(&tag_name)
        .to_string();
    let body = v
        .get("body")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .unwrap_or(RELEASES_PAGE_URL)
        .to_string();

    let assets = v
        .get("assets")
        .and_then(|x| x.as_array())
        .ok_or_else(|| "No release assets found".to_string())?;

    // Select platform-appropriate release asset
    #[cfg(windows)]
    let asset = assets
        .iter()
        .find(|a| {
            a.get("name")
                .and_then(|n| n.as_str())
                .map(|n| n.eq_ignore_ascii_case("taskscope.exe"))
                .unwrap_or(false)
        })
        .or_else(|| {
            assets.iter().find(|a| {
                a.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| n.to_lowercase().ends_with(".exe"))
                    .unwrap_or(false)
            })
        })
        .ok_or_else(|| "No .exe binary attached to latest release".to_string())?;

    #[cfg(target_os = "macos")]
    let asset = {
        assets
            .iter()
            .find(|a| {
                a.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| n.eq_ignore_ascii_case("taskscope-macos.zip"))
                    .unwrap_or(false)
            })
            .or_else(|| {
                assets.iter().find(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .map(|n| {
                            let l = n.to_lowercase();
                            l.contains("macos") && l.contains("universal") && l.ends_with(".zip")
                        })
                        .unwrap_or(false)
                })
            })
            .or_else(|| {
                assets.iter().find(|a| {
                    a.get("name")
                        .and_then(|n| n.as_str())
                        .map(|n| n.to_lowercase().contains("macos") && n.to_lowercase().ends_with(".zip"))
                        .unwrap_or(false)
                })
            })
            .ok_or_else(|| "No macOS archive attached to latest release".to_string())?
    };

    #[cfg(not(any(windows, target_os = "macos")))]
    let asset = assets
        .first()
        .ok_or_else(|| "No release binary attached".to_string())?;

    let asset_name = asset
        .get("name")
        .and_then(|x| x.as_str())
        .unwrap_or("taskscope.exe")
        .to_string();
    let download_url = asset
        .get("browser_download_url")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "Missing browser_download_url".to_string())?
        .to_string();
    let asset_size = asset.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
    let asset_sha256 = asset
        .get("digest")
        .and_then(|x| x.as_str())
        .filter(|d| d.starts_with("sha256:"))
        .and_then(normalize_sha256);
    let checksums_url = assets
        .iter()
        .find(|a| {
            a.get("name")
                .and_then(|n| n.as_str())
                .map(|n| n.eq_ignore_ascii_case("SHA256SUMS"))
                .unwrap_or(false)
        })
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|x| x.as_str())
        .map(str::to_string);

    Ok(ReleaseInfo {
        tag_name,
        version,
        title,
        body,
        html_url,
        download_url,
        asset_name,
        asset_size,
        asset_sha256,
        checksums_url,
    })
}

/// Checks GitHub Releases in a background thread.
/// When `silent == true` (startup auto-check), network errors quietly revert to `Idle`.
pub fn check_for_updates(shared: Arc<Mutex<UpdaterShared>>, repaint_ctx: egui::Context, silent: bool) {
    if let Ok(mut st) = shared.lock() {
        if matches!(
            st.status,
            UpdateStatus::Checking | UpdateStatus::Downloading { .. } | UpdateStatus::Applying { .. }
        ) {
            return;
        }
        st.status = UpdateStatus::Checking;
        st.last_checked_silent = silent;
    }
    repaint_ctx.request_repaint();

    thread::spawn(move || {
        if silent {
            thread::sleep(std::time::Duration::from_secs(2));
        }
        match fetch_latest_release() {
            Ok(info) => {
                if let Ok(mut st) = shared.lock() {
                    if is_newer(&info.tag_name, CURRENT_VERSION) {
                        st.status = UpdateStatus::Available(info);
                    } else {
                        st.status = UpdateStatus::UpToDate {
                            checked_at: Local::now(),
                        };
                    }
                }
            }
            Err(err) => {
                if let Ok(mut st) = shared.lock() {
                    st.status = if silent {
                        UpdateStatus::Idle
                    } else {
                        UpdateStatus::Error(err)
                    };
                }
            }
        }
        repaint_ctx.request_repaint();
    });
}

/// Downloads the release `.exe`, atomically swaps it in place of the running binary, and relaunches.
pub fn download_and_install(
    shared: Arc<Mutex<UpdaterShared>>,
    info: ReleaseInfo,
    repaint_ctx: egui::Context,
) {
    if let Ok(mut st) = shared.lock() {
        if matches!(
            st.status,
            UpdateStatus::Downloading { .. } | UpdateStatus::Applying { .. }
        ) {
            return;
        }
        st.status = UpdateStatus::Downloading {
            info: info.clone(),
            downloaded: 0,
            total: info.asset_size,
        };
    }
    repaint_ctx.request_repaint();

    thread::spawn(move || {
        let res = (|| -> Result<(), String> {
            let cur_exe = std::env::current_exe()
                .map_err(|e| format!("Cannot locate current executable: {}", e))?;
            let new_path = PathBuf::from(format!("{}.new", cur_exe.display()));
            let old_path = PathBuf::from(format!("{}.old", cur_exe.display()));
            // Removes the partial/rejected download on every exit path. After a successful
            // install the file has been renamed away, so this is a no-op.
            let _new_guard = RemoveOnDrop(new_path.clone());

            // Resolve the expected checksum first: never install a binary we cannot verify.
            let expected_sha256 = resolve_expected_sha256(&info)?;

            let file = File::create(&new_path).map_err(|e| {
                format!(
                    "Cannot write to {} (try running as Administrator or moving to a writable folder): {}",
                    new_path.display(),
                    e
                )
            })?;
            let mut writer = HashingWriter {
                inner: file,
                hasher: <sha2::Sha256 as sha2::Digest>::new(),
            };

            let mut last_ui_report: u64 = 0;
            let expected = info.asset_size;
            let dl_res = win_http::stream_get(
                &info.download_url,
                "Accept: application/octet-stream\r\n",
                &mut writer,
                |done, total| {
                    let tot = if total > 0 { total } else { expected };
                    if done.saturating_sub(last_ui_report) >= 128 * 1024 || done == tot {
                        last_ui_report = done;
                        if let Ok(mut st) = shared.lock() {
                            st.status = UpdateStatus::Downloading {
                                info: info.clone(),
                                downloaded: done,
                                total: tot,
                            };
                        }
                        repaint_ctx.request_repaint();
                    }
                },
            );
            let HashingWriter { inner: file, hasher } = writer;
            let flush_res = file.sync_all();
            drop(file);
            let actual_sha256 = to_hex(&sha2::Digest::finalize(hasher));

            let bytes_written = dl_res.and_then(|n| {
                flush_res.map_err(|e| format!("Write error: {}", e))?;
                Ok(n)
            })?;

            // Verify PE binary integrity ("MZ" magic + plausible size + exact size if reported)
            if bytes_written < 512 * 1024 {
                return Err(format!("Downloaded file too small ({} bytes)", bytes_written));
            }
            if expected > 0 && bytes_written != expected {
                return Err(format!(
                    "Incomplete download ({} / {} bytes)",
                    bytes_written, expected
                ));
            }
            if actual_sha256 != expected_sha256 {
                return Err(format!(
                    "Checksum mismatch: the download may be corrupted or tampered with (expected {}, got {})",
                    expected_sha256, actual_sha256
                ));
            }
            #[cfg(windows)]
            {
                let mut magic = [0u8; 2];
                File::open(&new_path)
                    .and_then(|mut f| f.read_exact(&mut magic))
                    .map_err(|e| format!("Read verification failed: {}", e))?;
                if &magic != b"MZ" {
                    return Err("Downloaded file is not a valid Windows executable".into());
                }
            }

            if let Ok(mut st) = shared.lock() {
                st.status = UpdateStatus::Applying {
                    version: info.version.clone(),
                };
            }
            repaint_ctx.request_repaint();

            #[cfg(windows)]
            {
                // Atomic Win32 self-replace: Windows permits renaming a running .exe!
                if old_path.exists() {
                    let _ = fs::remove_file(&old_path);
                }
                fs::rename(&cur_exe, &old_path)
                    .map_err(|e| format!("Failed to stage old executable: {}", e))?;
                if let Err(e) = fs::rename(&new_path, &cur_exe) {
                    // Roll back so the user is never left without an executable
                    let _ = fs::rename(&old_path, &cur_exe);
                    return Err(format!("Failed to install new executable: {}", e));
                }

                // Relaunch the newly installed version
                Command::new(&cur_exe)
                    .spawn()
                    .map_err(|e| format!("Updated, but failed to relaunch: {}", e))?;
            }

            #[cfg(not(windows))]
            unix_install::install(&info, &cur_exe, &new_path, &old_path)?;

            if let Ok(mut st) = shared.lock() {
                st.should_exit = true;
            }
            repaint_ctx.request_repaint();
            Ok(())
        })();

        if let Err(err) = res {
            if let Ok(mut st) = shared.lock() {
                st.status = UpdateStatus::Error(err);
            }
            repaint_ctx.request_repaint();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_compare() {
        assert_eq!(parse_semver("v0.6.0"), Some((0, 6, 0)));
        assert_eq!(parse_semver("0.6.1-beta"), Some((0, 6, 1)));
        assert!(is_newer("v0.6.1", "0.6.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.6.0", "0.6.0"));
        assert!(!is_newer("v0.5.0", "0.6.0"));
    }

    #[test]
    fn test_parse_https_url() {
        let (h, p, path) =
            parse_https_url("https://api.github.com/repos/tomohir0m/taskscope/releases/latest")
                .unwrap();
        assert_eq!(h, "api.github.com");
        assert_eq!(p, 443);
        assert_eq!(path, "/repos/tomohir0m/taskscope/releases/latest");
    }

    const H1: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[test]
    fn test_normalize_sha256() {
        assert_eq!(normalize_sha256(&format!("sha256:{}", H1.to_uppercase())), Some(H1.into()));
        assert_eq!(normalize_sha256("abc"), None);
        assert_eq!(normalize_sha256(&format!("{}zz", &H1[..62])), None);
    }

    #[test]
    fn test_parse_sha256sums() {
        let text = format!(
            "{h}  taskscope.exe\n{h2} *taskscope-macos.zip\n",
            h = H1,
            h2 = "a".repeat(64)
        );
        assert_eq!(parse_sha256sums(&text, "taskscope.exe"), Some(H1.into()));
        assert_eq!(parse_sha256sums(&text, "taskscope-macos.zip"), Some("a".repeat(64)));
        assert_eq!(parse_sha256sums(&text, "other.exe"), None);
        // Name must match exactly, not as a suffix
        assert_eq!(parse_sha256sums(&text, "scope.exe"), None);
    }

    #[test]
    fn test_hashing_writer() {
        use std::io::Write;
        let mut w = HashingWriter {
            inner: Vec::new(),
            hasher: <sha2::Sha256 as sha2::Digest>::new(),
        };
        w.write_all(b"abc").unwrap();
        assert_eq!(w.inner, b"abc");
        assert_eq!(
            to_hex(&sha2::Digest::finalize(w.hasher)),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    fn info_with(sha: Option<&str>) -> ReleaseInfo {
        ReleaseInfo {
            tag_name: "v1.0.0".into(),
            version: "1.0.0".into(),
            title: String::new(),
            body: String::new(),
            html_url: String::new(),
            download_url: String::new(),
            asset_name: "taskscope.exe".into(),
            asset_size: 0,
            asset_sha256: sha.map(str::to_string),
            checksums_url: None,
        }
    }

    #[test]
    fn test_enclosing_app_bundle() {
        let exe = Path::new("/Applications/TASKSCOPE.app/Contents/MacOS/taskscope");
        assert_eq!(
            enclosing_app_bundle(exe),
            Some(PathBuf::from("/Applications/TASKSCOPE.app"))
        );
        assert_eq!(
            enclosing_app_bundle(Path::new("/Users/me/My Tools.APP/Contents/MacOS/taskscope")),
            Some(PathBuf::from("/Users/me/My Tools.APP"))
        );
        assert_eq!(enclosing_app_bundle(Path::new("/usr/local/bin/taskscope")), None);
        assert_eq!(
            enclosing_app_bundle(Path::new("/x/TASKSCOPE/Contents/MacOS/taskscope")),
            None
        );
    }

    #[test]
    fn test_remove_on_drop_cleans_file() {
        let p = std::env::temp_dir().join(format!("taskscope-rod-{}", std::process::id()));
        fs::write(&p, b"x").unwrap();
        drop(RemoveOnDrop(p.clone()));
        assert!(!p.exists());
    }

    #[test]
    fn test_resolve_expected_sha256_requires_a_source() {
        assert_eq!(resolve_expected_sha256(&info_with(Some(H1))).unwrap(), H1);
        assert!(resolve_expected_sha256(&info_with(None)).is_err());
    }

    #[test]
    #[ignore]
    fn test_live_github_latest_release() {
        let info = fetch_latest_release().expect("WinHTTP fetch_latest_release failed");
        println!(
            "LIVE RELEASE: tag={} asset={} size={} url={}",
            info.tag_name, info.asset_name, info.asset_size, info.download_url
        );
        assert!(info.tag_name.starts_with('v'));
        assert!(info.asset_name.to_lowercase().ends_with(".exe"));
        assert!(info.asset_size > 1_000_000);
    }
}
