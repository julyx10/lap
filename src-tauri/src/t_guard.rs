//! Checks for values the interface sends to commands that open links, launch
//! programs, preview files or download from the network.

use std::net::IpAddr;
use std::path::Path;

pub fn external_url(url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "Invalid link".to_string())?;
    match parsed.scheme() {
        "https" | "http" | "maps" => Ok(()),
        other => Err(format!("Links of type '{}' are not opened", other)),
    }
}

pub fn download_url(url: &str) -> Result<reqwest::Url, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("Invalid URL: {}", e))?;
    match parsed.scheme() {
        "https" | "http" => Ok(parsed),
        _ => Err("Only http and https downloads are supported".to_string()),
    }
}

/// This machine and link-local addresses (which include cloud metadata
/// services). Private network addresses stay allowed so that images can be
/// dragged from a server at home or in an office.
pub fn blocked_download_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_link_local() || v4.is_unspecified()
                || v4.is_multicast() || v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unicast_link_local() || v6.is_unspecified()
                || v6.is_multicast()
        }
    }
}

pub fn existing_local_path(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    if path.is_absolute() && path.exists() {
        Ok(())
    } else {
        Err("Path is not an existing local file or folder".to_string())
    }
}

pub fn standalone_preview_path(path: &str) -> Result<(), String> {
    existing_local_path(path)?;
    crate::t_cmds::classify_standalone_file_type(Path::new(path))
        .map(|_| ())
        .ok_or_else(|| "Not a supported media file".to_string())
}

/// Folders that the operating system launches when asked to "open" them.
const BUNDLE_EXTENSIONS: [&str; 8] =
    ["app", "bundle", "mpkg", "pkg", "plugin", "prefpane", "saver", "workflow"];

pub fn reveal_in_parent(path: &Path, is_dir: bool) -> bool {
    !is_dir
        || path.extension().and_then(|e| e.to_str()).is_some_and(|extension| {
            BUNDLE_EXTENSIONS.iter().any(|b| extension.eq_ignore_ascii_case(b))
        })
}

/// Allow `app_path` if the user approved it before, otherwise ask and remember.
pub fn approve_app(
    store: &Path,
    app_path: &str,
    ask: impl FnOnce() -> bool,
) -> Result<(), String> {
    let mut approved: Vec<String> = std::fs::read(store)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    if approved.iter().any(|known| known == app_path) {
        return Ok(());
    }
    if !ask() {
        return Err("Opening with this app was not allowed".to_string());
    }
    approved.push(app_path.to_string());
    if let Some(parent) = store.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec_pretty(&approved).map_err(|e| e.to_string())?;
    std::fs::write(store, json).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_map_links_are_opened() {
        for url in ["https://github.com/x", "http://example.com", "maps://?ll=1,2&q=Lap"] {
            assert!(external_url(url).is_ok(), "{url}");
        }
        for url in ["file:///etc/hosts", "smb://host/share", "javascript:void(0)", "/usr/bin/env", ""] {
            assert!(external_url(url).is_err(), "{url}");
        }
    }

    #[test]
    fn downloads_are_web_only_and_not_to_this_machine() {
        assert!(download_url("https://example.com/a.jpg").is_ok());
        assert!(download_url("ftp://example.com/a.jpg").is_err());
        assert!(download_url("file:///tmp/a.jpg").is_err());
        for ip in ["127.0.0.1", "::1", "0.0.0.0", "169.254.169.254", "fe80::1", "::ffff:127.0.0.1"] {
            assert!(blocked_download_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "192.168.1.10", "2606:4700::1111"] {
            assert!(!blocked_download_ip(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn paths_must_be_absolute_and_exist() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        assert!(existing_local_path(file.to_str().unwrap()).is_ok());
        for path in ["a.jpg", "--flag", "", "/no/such/file.jpg"] {
            assert!(existing_local_path(path).is_err(), "{path}");
        }
    }

    #[test]
    fn standalone_previews_are_limited_to_media_files() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("a.JPG");
        let other = dir.path().join("notes.txt");
        std::fs::write(&image, b"x").unwrap();
        std::fs::write(&other, b"x").unwrap();
        assert!(standalone_preview_path(image.to_str().unwrap()).is_ok());
        assert!(standalone_preview_path(other.to_str().unwrap()).is_err());
        assert!(standalone_preview_path("a.jpg").is_err());
    }

    #[test]
    fn bundles_are_revealed_not_launched() {
        assert!(reveal_in_parent(Path::new("/x/Tool.app"), true));
        assert!(reveal_in_parent(Path::new("/x/photo.jpg"), false));
        assert!(!reveal_in_parent(Path::new("/x/2024.01"), true));
    }

    #[test]
    fn an_app_runs_only_after_the_user_approves_it_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("nested").join("apps.json");
        assert!(approve_app(&store, "/opt/editor", || false).is_err());
        let mut asked = 0;
        assert!(approve_app(&store, "/opt/editor", || { asked += 1; true }).is_ok());
        assert!(approve_app(&store, "/opt/editor", || { asked += 1; false }).is_ok());
        assert_eq!(asked, 1);
        assert!(approve_app(&store, "/opt/other", || false).is_err());
    }
}
