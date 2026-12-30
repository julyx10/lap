//! Checks for values the interface sends to commands that open links, launch
//! programs or download from the network.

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

/// Folders that the operating system launches when asked to "open" them.
#[cfg(any(target_os = "macos", test))]
const BUNDLE_EXTENSIONS: [&str; 8] =
    ["app", "bundle", "mpkg", "pkg", "plugin", "prefpane", "saver", "workflow"];

#[cfg(any(target_os = "macos", test))]
pub fn reveal_in_parent(path: &Path, is_dir: bool) -> bool {
    !is_dir
        || path.extension().and_then(|e| e.to_str()).is_some_and(|extension| {
            BUNDLE_EXTENSIONS.iter().any(|b| extension.eq_ignore_ascii_case(b))
        })
}

// External apps configured in Settings. The interface stores its own copy for
// display, but that copy can be changed by anything running in the interface, so
// the backend keeps the list that decides what may be launched.

fn read_external_apps(store: &Path) -> Vec<String> {
    std::fs::read(store)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_external_apps(store: &Path, apps: &[String]) -> Result<(), String> {
    if let Some(parent) = store.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_vec_pretty(apps).map_err(|e| e.to_string())?;
    std::fs::write(store, json).map_err(|e| e.to_string())
}

/// Carry over apps configured before the backend kept this list. Does nothing
/// once the list exists, even if it is empty.
pub fn seed_external_apps(store: &Path, apps: Vec<String>) -> Result<(), String> {
    if store.exists() {
        return Ok(());
    }
    write_external_apps(store, &apps)
}

pub fn add_external_app(store: &Path, app_path: &str) -> Result<(), String> {
    let mut apps = read_external_apps(store);
    if apps.iter().any(|known| known == app_path) {
        return Ok(());
    }
    apps.push(app_path.to_string());
    write_external_apps(store, &apps)
}

pub fn remove_external_app(store: &Path, app_path: &str) -> Result<(), String> {
    let mut apps = read_external_apps(store);
    apps.retain(|known| known != app_path);
    write_external_apps(store, &apps)
}

pub fn require_external_app(store: &Path, app_path: &str) -> Result<(), String> {
    if read_external_apps(store).iter().any(|known| known == app_path) {
        Ok(())
    } else {
        Err("This app is not configured in Settings".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("lap-guard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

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
        let dir = temp_dir();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        assert!(existing_local_path(file.to_str().unwrap()).is_ok());
        for path in ["a.jpg", "--flag", "", "/no/such/file.jpg"] {
            assert!(existing_local_path(path).is_err(), "{path}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn bundles_are_revealed_not_launched() {
        assert!(reveal_in_parent(Path::new("/x/Tool.app"), true));
        assert!(reveal_in_parent(Path::new("/x/photo.jpg"), false));
        assert!(!reveal_in_parent(Path::new("/x/2024.01"), true));
    }

    #[test]
    fn only_apps_configured_through_the_backend_may_run() {
        let dir = temp_dir();
        let store = dir.join("nested").join("apps.json");
        assert!(require_external_app(&store, "/opt/editor").is_err());
        add_external_app(&store, "/opt/editor").unwrap();
        add_external_app(&store, "/opt/editor").unwrap();
        assert!(require_external_app(&store, "/opt/editor").is_ok());
        assert!(require_external_app(&store, "/opt/other").is_err());
        remove_external_app(&store, "/opt/editor").unwrap();
        assert!(require_external_app(&store, "/opt/editor").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn existing_settings_are_carried_over_only_once() {
        let dir = temp_dir();
        let store = dir.join("apps.json");
        seed_external_apps(&store, vec!["/opt/editor".into()]).unwrap();
        assert!(require_external_app(&store, "/opt/editor").is_ok());
        seed_external_apps(&store, vec!["/opt/other".into()]).unwrap();
        assert!(require_external_app(&store, "/opt/other").is_err());

        // Having no apps configured also closes the one-time import.
        let empty = dir.join("empty.json");
        seed_external_apps(&empty, vec![]).unwrap();
        seed_external_apps(&empty, vec!["/opt/other".into()]).unwrap();
        assert!(require_external_app(&empty, "/opt/other").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
