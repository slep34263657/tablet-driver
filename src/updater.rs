use serde::Deserialize;
use std::fs;
use std::io::{Cursor, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_URL: &str =
    "https://api.github.com/repos/slep34263657/tablet-driver/releases/latest";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub download_url: String,
}

#[derive(Debug, Clone)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available(UpdateInfo),
    Downloading,
    Error(String),
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split('-').next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote_tag: &str, current: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn check_latest_release() -> Result<Option<UpdateInfo>, String> {
    let resp = ureq::get(RELEASES_API_URL)
        .set("User-Agent", "tablet-driver")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Update check failed: {}", e))?;

    let body = resp
        .into_string()
        .map_err(|e| format!("Failed reading release response: {}", e))?;
    let rel: GhRelease = serde_json::from_str(&body)
        .map_err(|e| format!("Invalid release response: {}", e))?;

    if !is_newer(&rel.tag_name, CURRENT_VERSION) {
        return Ok(None);
    }

    let asset = rel
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
        .ok_or_else(|| "Release has no zip asset".to_string())?;

    let version = rel.tag_name.trim_start_matches(['v', 'V']).to_string();
    if !is_allowed_download_url(&asset.browser_download_url) {
        return Err("Release asset URL is not an allowed HTTPS GitHub URL".to_string());
    }
    Ok(Some(UpdateInfo {
        version,
        download_url: asset.browser_download_url.clone(),
    }))
}

fn is_allowed_download_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let (host, path) = match rest.split_once('/') {
        Some((h, p)) => (h, p),
        None => return false,
    };
    if host.eq_ignore_ascii_case("github.com") {
        path.starts_with("slep34263657/tablet-driver/releases/download/")
    } else {
        host.eq_ignore_ascii_case("objects.githubusercontent.com")
    }
}

fn create_unique_update_dir() -> Result<PathBuf, String> {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let base = std::env::temp_dir();
    for attempt in 0..8u32 {
        let dir = base.join(format!("tablet-driver-update-{}-{}-{}", pid, nanos, attempt));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Temp dir error: {}", e)),
        }
    }
    Err("Failed to create unique temp directory".to_string())
}

fn escape_cmd_path(path: &Path) -> Result<String, String> {
    let s = path.to_string_lossy();
    if s.contains(['"', '\r', '\n', '\0']) {
        return Err("Path contains unsupported characters for updater script".to_string());
    }
    Ok(s.replace('%', "%%"))
}

/// Downloads the release zip, stages files in %TEMP%, and launches a detached swap script.
/// Caller should exit immediately after receiving Ok(()).
pub fn download_and_apply_update(info: &UpdateInfo) -> Result<(), String> {
    if !is_allowed_download_url(&info.download_url) {
        return Err("Blocked update download URL".to_string());
    }

    let exe_path = std::env::current_exe().map_err(|e| format!("exe path: {}", e))?;
    let install_dir = exe_path
        .parent()
        .ok_or_else(|| "Missing install directory".to_string())?;

    let resp = ureq::get(&info.download_url)
        .set("User-Agent", "tablet-driver")
        .call()
        .map_err(|e| format!("Download failed: {}", e))?;

    let mut bytes = Vec::with_capacity(4 * 1024 * 1024);
    resp.into_reader()
        .take(128 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Read failed: {}", e))?;

    let tmp_root = create_unique_update_dir()?;
    let stage_dir = tmp_root.join("stage");
    fs::create_dir(&stage_dir).map_err(|e| format!("Temp dir error: {}", e))?;

    const MAX_ZIP_ENTRIES: usize = 2048;
    const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
    const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;

    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Invalid zip: {}", e))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        let _ = fs::remove_dir_all(&tmp_root);
        return Err("Update archive has too many entries".to_string());
    }

    let mut total_bytes = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| format!("Zip entry: {}", e))?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out_path = stage_dir.join(&rel);
        if entry.is_dir() {
            let _ = fs::create_dir_all(&out_path);
        } else {
            if let Some(parent) = out_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let remaining = MAX_TOTAL_BYTES.saturating_sub(total_bytes);
            let limit = MAX_ENTRY_BYTES.min(remaining);
            if limit == 0 {
                let _ = fs::remove_dir_all(&tmp_root);
                return Err("Update archive exceeds extraction size limit".to_string());
            }
            let mut out_file =
                fs::File::create(&out_path).map_err(|e| format!("Extract create: {}", e))?;
            let copied = std::io::copy(&mut entry.take(limit + 1), &mut out_file)
                .map_err(|e| format!("Extract copy: {}", e))?;
            if copied > limit {
                let _ = fs::remove_dir_all(&tmp_root);
                return Err("Update archive exceeds extraction size limit".to_string());
            }
            total_bytes = total_bytes.saturating_add(copied);
        }
    }

    let staged_exe = find_staged_exe(&stage_dir)
        .ok_or_else(|| "Update archive missing tablet-driver.exe".to_string())?;
    let staged_root = staged_exe.parent().unwrap_or(&stage_dir);

    let staged_exe_s = escape_cmd_path(&staged_exe)?;
    let exe_dst_s = escape_cmd_path(&exe_path)?;
    let staged_bridge_s = escape_cmd_path(&staged_root.join("bridge"))?;
    let dst_bridge_s = escape_cmd_path(&install_dir.join("bridge"))?;
    let staged_configs_s = escape_cmd_path(&staged_root.join("configs"))?;
    let dst_configs_s = escape_cmd_path(&install_dir.join("configs"))?;
    let tmp_root_s = escape_cmd_path(&tmp_root)?;

    let script_path = tmp_root.join("apply.cmd");
    let pid = std::process::id();
    let script = format!(
        "@echo off\r\n\
         setlocal\r\n\
         for /L %%i in (1,1,30) do (\r\n\
           tasklist /FI \"PID eq {pid}\" 2>NUL | find /I \"{pid}\" >NUL\r\n\
           if errorlevel 1 goto copy_files\r\n\
           timeout /t 1 /nobreak >NUL\r\n\
         )\r\n\
         :copy_files\r\n\
         copy /Y \"{staged_exe}\" \"{exe_dst}\" >NUL\r\n\
         if exist \"{staged_bridge}\" xcopy /E /Y /I /Q \"{staged_bridge}\" \"{dst_bridge}\" >NUL\r\n\
         if exist \"{staged_configs}\" xcopy /E /Y /I /Q \"{staged_configs}\" \"{dst_configs}\" >NUL\r\n\
         start \"\" \"{exe_dst}\"\r\n\
         rmdir /S /Q \"{tmp_root}\" >NUL 2>&1\r\n",
        pid = pid,
        staged_exe = staged_exe_s,
        exe_dst = exe_dst_s,
        staged_bridge = staged_bridge_s,
        dst_bridge = dst_bridge_s,
        staged_configs = staged_configs_s,
        dst_configs = dst_configs_s,
        tmp_root = tmp_root_s,
    );
    fs::write(&script_path, script).map_err(|e| format!("Script write: {}", e))?;

    Command::new("cmd.exe")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Launch updater failed: {}", e))?;

    Ok(())
}

fn find_staged_exe(dir: &Path) -> Option<PathBuf> {
    let direct = dir.join("tablet-driver.exe");
    if direct.exists() {
        return Some(direct);
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path().join("tablet-driver.exe");
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}
