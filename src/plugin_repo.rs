use crate::plugin_host::PluginHost;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
struct RawRepoPlugin {
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "Owner", default)]
    owner: String,
    #[serde(rename = "Description", default)]
    description: String,
    #[serde(rename = "PluginVersion", default)]
    plugin_version: String,
    #[serde(rename = "SupportedDriverVersion", default)]
    supported_driver_version: String,
    #[serde(rename = "DownloadUrl", default)]
    download_url: String,
    #[serde(rename = "CompressionFormat", default)]
    compression_format: String,
}

#[derive(Debug, Clone)]
pub struct RepoPlugin {
    pub name: String,
    pub owner: String,
    pub description: String,
    pub version: String,
    pub download_url: String,
    pub folder_name: String,
    pub installed: bool,
    pub is_popular: bool,
    pub repo_source: String,
}

fn parse_ver(s: &str) -> Vec<u32> {
    s.split('.')
        .filter_map(|p| p.parse::<u32>().ok())
        .collect()
}

fn sanitize_folder(owner: &str, name: &str) -> String {
    let raw = format!("{}_{}", owner, name);
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn is_popular_plugin(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("chatter exterminator")
        || n.contains("radial follow")
        || n.contains("temporal resampler")
}

pub fn plugin_install_dir(folder_name: &str) -> PathBuf {
    PluginHost::plugins_dir().join(folder_name)
}

/// Resolves a user-entered repo string ("owner/repo", GitHub URL, or direct .zip URL)
/// into candidate archive URLs to try (supports both `master` and `main` branches).
fn candidate_archive_urls(repo: &str) -> Vec<String> {
    let trimmed = repo.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.ends_with(".zip") {
        return vec![trimmed.to_string()];
    }
    let slug = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("github.com/"))
        .unwrap_or(trimmed)
        .trim_end_matches(".git")
        .trim_end_matches('/');

    vec![
        format!("https://github.com/{slug}/archive/refs/heads/master.zip"),
        format!("https://github.com/{slug}/archive/refs/heads/main.zip"),
    ]
}

fn fetch_archive_bytes(repo: &str) -> Result<Vec<u8>, String> {
    let urls = candidate_archive_urls(repo);
    let mut last_err = "Empty repository URL".to_string();
    for url in urls {
        match ureq::get(&url)
            .set("User-Agent", "tablet-driver/0.1")
            .call()
        {
            Ok(resp) => {
                let mut bytes = Vec::new();
                resp.into_reader()
                    .take(32 * 1024 * 1024)
                    .read_to_end(&mut bytes)
                    .map_err(|e| format!("Read error: {e}"))?;
                return Ok(bytes);
            }
            Err(e) => {
                last_err = format!("{repo}: {e}");
            }
        }
    }
    Err(last_err)
}

/// Fetches the merged plugin catalog from all configured plugin repositories.
pub fn fetch_catalogs(repos: &[String]) -> Result<Vec<RepoPlugin>, String> {
    let mut best: BTreeMap<(String, String, String), (Vec<u32>, Vec<u32>, RawRepoPlugin, String)> =
        BTreeMap::new();
    let mut errors = Vec::new();

    for repo in repos {
        let bytes = match fetch_archive_bytes(repo) {
            Ok(b) => b,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };

        let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(bytes)) else {
            errors.push(format!("{repo}: invalid zip archive"));
            continue;
        };

        let is_official = repo.to_lowercase().contains("opentabletdriver/plugin-repository");

        for i in 0..archive.len() {
            let Ok(mut file) = archive.by_index(i) else {
                continue;
            };
            let path = file.name().to_string();
            if !path.ends_with(".json") {
                continue;
            }
            // Official OTD repo has older 0.5.x folders we skip; custom repos allow any 0.6.x or flat JSON
            if is_official && !path.contains("/Repository/0.6.") {
                continue;
            }
            let mut text = String::new();
            if file.read_to_string(&mut text).is_err() {
                continue;
            }
            let Ok(raw) = serde_json::from_str::<RawRepoPlugin>(&text) else {
                continue;
            };
            if raw.name.is_empty() || raw.download_url.is_empty() {
                continue;
            }
            if !raw.compression_format.is_empty()
                && !raw.compression_format.eq_ignore_ascii_case("zip")
            {
                continue;
            }

            let key = (
                repo.to_lowercase(),
                raw.owner.to_lowercase(),
                raw.name.to_lowercase(),
            );
            let drv_v = parse_ver(&raw.supported_driver_version);
            let plug_v = parse_ver(&raw.plugin_version);
            match best.get(&key) {
                Some((cur_d, cur_p, _, _)) if (cur_d, cur_p) >= (&drv_v, &plug_v) => {}
                _ => {
                    best.insert(key, (drv_v, plug_v, raw, repo.clone()));
                }
            }
        }
    }

    if best.is_empty() && !errors.is_empty() {
        return Err(errors.join(" | "));
    }

    let mut list: Vec<RepoPlugin> = best
        .into_values()
        .map(|(_, _, raw, repo_source)| {
            let folder_name = sanitize_folder(&raw.owner, &raw.name);
            let installed = plugin_install_dir(&folder_name).is_dir();
            let desc = raw
                .description
                .replace('\r', " ")
                .replace('\n', " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let is_popular = is_popular_plugin(&raw.name);
            RepoPlugin {
                name: raw.name,
                owner: raw.owner,
                description: desc,
                version: raw.plugin_version,
                download_url: raw.download_url,
                folder_name,
                installed,
                is_popular,
                repo_source,
            }
        })
        .collect();

    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(list)
}

/// Downloads and extracts an OTD plugin `.zip` into `plugins/<folder_name>/`.
pub fn install_plugin(plugin: &RepoPlugin) -> Result<(), String> {
    let resp = ureq::get(&plugin.download_url)
        .set("User-Agent", "tablet-driver/0.1")
        .call()
        .map_err(|e| format!("Download failed: {e}"))?;

    let mut bytes = Vec::new();
    resp.into_reader()
        .take(64 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Read failed: {e}"))?;

    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("Invalid plugin zip: {e}"))?;

    let target_dir = plugin_install_dir(&plugin.folder_name);
    let _ = fs::remove_dir_all(&target_dir);
    fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = target_dir.join(rel);
        if let Some(parent) = out_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
        fs::write(&out_path, &data).map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// Removes an installed plugin folder from `plugins/`.
pub fn uninstall_plugin(plugin: &RepoPlugin) -> Result<(), String> {
    let target_dir = plugin_install_dir(&plugin.folder_name);
    if target_dir.is_dir() {
        fs::remove_dir_all(&target_dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}
