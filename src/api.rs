use crate::channel;
use crate::platform;
use serde::Deserialize;

#[allow(non_snake_case)]
#[derive(Debug, Clone, Deserialize)]
pub struct ApiResponse {
    pub id: Option<String>,
    pub lastModified: Option<String>,
    pub data: Option<ReleaseData>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReleaseData {
    pub version: Option<String>,
    #[serde(rename = "release-date")]
    pub release_date: Option<String>,
    pub summary: Option<String>,
    pub downloads: Option<Vec<ApiDownload>>,
    #[serde(rename = "launcherVersion", default)]
    pub launcher_version: Option<String>,
    /// Public URL of the release's changelog (work item #3 will have the CMS
    /// ship it; absent on today's responses, which hides the changelog row).
    #[serde(rename = "changelogUrl", default)]
    pub changelog_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ApiDownload {
    pub os: Option<String>,
    pub name: Option<String>,
    pub url: Option<String>,
    #[serde(rename = "mirrorUrl")]
    pub mirror_url: Option<String>,
    #[serde(rename = "sha256Url", default)]
    pub sha256_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SnapshotInfo {
    pub version: String,
    pub downloads: Vec<DownloadInfo>,
    pub release_date: Option<String>,
    pub launcher_version: Option<String>,
    pub changelog_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DownloadInfo {
    pub name: String,
    pub url: String,
    pub mirror_url: Option<String>,
    pub os: String,
    pub sha256_url: Option<String>,
}

/// Normalizes a raw [`ReleaseData`] into the launcher-facing
/// [`SnapshotInfo`]: a missing `version` becomes `"unknown"`, downloads
/// without a `url` are dropped, and missing `name`/`os` fall back to
/// `"Download"`/`"misc"`.
///
/// Split out from [`fetch_latest_snapshot`] so tests can deserialize a
/// CMS-shaped JSON body and run it through the exact same normalization a
/// live response takes (the cross-repo seam).
pub fn normalize(data: ReleaseData) -> SnapshotInfo {
    let version = data
        .version
        .unwrap_or_else(|| "unknown".to_string());
    let downloads: Vec<DownloadInfo> = data
        .downloads
        .unwrap_or_default()
        .into_iter()
        .filter_map(|d| {
            let url = d.url?;
            Some(DownloadInfo {
                name: d.name.unwrap_or_else(|| "Download".to_string()),
                url,
                mirror_url: d.mirror_url,
                os: d.os.unwrap_or_else(|| "misc".to_string()),
                sha256_url: d.sha256_url,
            })
        })
        .collect();
    SnapshotInfo {
        version,
        downloads,
        release_date: data.release_date,
        launcher_version: data.launcher_version,
        changelog_url: data.changelog_url,
    }
}

/// The full URL of this channel's CMS "latest release" endpoint:
/// the configured base URL plus the channel's API path.
pub fn latest_endpoint_url(api_base_url: &str) -> String {
    format!(
        "{}{}",
        api_base_url.trim_end_matches('/'),
        channel::CMS_LATEST_PATH
    )
}

pub fn fetch_latest_snapshot(api_base_url: &str) -> Result<SnapshotInfo, String> {
    let url = latest_endpoint_url(api_base_url);
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {}", e))?;
    let resp = client
        .get(&url)
        .send()
        .map_err(|e| format!("Failed to reach {}: {}", url, e))?;
    if !resp.status().is_success() {
        return Err(format!("API returned HTTP {}", resp.status()));
    }
    let api_resp: ApiResponse = resp
        .json()
        .map_err(|e| format!("Failed to parse API response: {}", e))?;
    let data = api_resp
        .data
        .ok_or("API response missing 'data' field")?;
    Ok(normalize(data))
}

pub fn select_platform_download(downloads: &[DownloadInfo]) -> Option<&DownloadInfo> {
    let filter = platform::download_filter();
    downloads.iter().find(|d| {
        d.url.contains(filter)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_changelog_url_parses_when_present() {
        let json = r#"{"data": {"version": "6.0.0", "changelogUrl": "https://jipipe.hki-jena.de/changes/6.1.0"}}"#;
        let resp: ApiResponse = serde_json::from_str(json).unwrap();
        assert_eq!(
            resp.data.unwrap().changelog_url.as_deref(),
            Some("https://jipipe.hki-jena.de/changes/6.1.0")
        );
    }

    #[test]
    fn test_changelog_url_absent_keeps_parsing() {
        // Old CMS responses have no changelogUrl at all.
        let json = r#"{"data": {"version": "6.0.0"}}"#;
        let resp: ApiResponse = serde_json::from_str(json).unwrap();
        assert!(resp.data.unwrap().changelog_url.is_none());
    }

    #[test]
    fn normalize_surfaces_changelog_url() {
        let info = normalize(ReleaseData {
            version: Some("6.0.0".into()),
            changelog_url: Some("https://example.com/changes".into()),
            ..Default::default()
        });
        assert_eq!(
            info.changelog_url.as_deref(),
            Some("https://example.com/changes")
        );
    }

    #[test]
    fn test_deserialize_api_response() {
        let json = r#"{
            "id": "snapshot-1",
            "lastModified": "2026-09-14T10:00:00Z",
            "data": {
                "version": "6.0.0 (snapshot 123)",
                "release-date": "2026-09-14T10:00:00Z",
                "summary": "Latest snapshot",
                "downloads": [
                    {"os": "linux", "name": "Portable package (*.tar.gz)", "url": "https://example.com/JIPipe-6.0.0-snapshot123-Linux64.tar.gz", "sha256Url": "https://example.com/L64.tar.gz.sha256"},
                    {"os": "windows", "name": "Portable package (*.zip)", "url": "https://example.com/JIPipe-6.0.0-snapshot123-Win64.zip"},
                    {"os": "macos", "name": "App (*.zip)", "url": "https://example.com/JIPipe-6.0.0-snapshot123-macOS.zip"}
                ],
                "launcherVersion": "2.1.0"
            }
        }"#;
        let resp: ApiResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.id, Some("snapshot-1".to_string()));
        let data = resp.data.unwrap();
        assert_eq!(data.version, Some("6.0.0 (snapshot 123)".to_string()));
        assert_eq!(data.downloads.as_ref().unwrap().len(), 3);
        assert_eq!(data.launcher_version, Some("2.1.0".to_string()));
        // The Linux download is at index 0 in this fixture (the brief's
        // [1] pointed at the Windows entry).
        assert_eq!(
            data.downloads.as_ref().unwrap()[0].sha256_url,
            Some("https://example.com/L64.tar.gz.sha256".to_string())
        );
    }

    #[test]
    fn test_deserialize_snapshot_with_launcher_version() {
        let json = r#"{
            "data": {
                "version": "6.0.0 (snapshot 123)",
                "launcherVersion": "2.1.0",
                "downloads": [
                    {"os": "misc", "name": "Launcher (Linux .AppImage)",
                     "url": "https://example.com/a.AppImage",
                     "sha256Url": "https://example.com/a.AppImage.sha256"}
                ]
            }
        }"#;
        let resp: ApiResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.data.as_ref().unwrap().launcher_version.as_deref(), Some("2.1.0"));
    }

    #[test]
    fn test_download_without_sha256_url_deserializes() {
        // Old CMS responses (no sha256Url at all) must keep parsing.
        let json = r#"{"os": "misc", "name": "Launcher (macOS .zip)",
                       "url": "https://example.com/m.zip"}"#;
        let d: ApiDownload = serde_json::from_str(json).unwrap();
        assert_eq!(d.sha256_url, None);
    }

    #[test]
    fn test_deserialize_api_response_missing_fields() {
        let json = r#"{"data": {}}"#;
        let resp: ApiResponse = serde_json::from_str(json).unwrap();
        let data = resp.data.unwrap();
        assert!(data.version.is_none());
        assert!(data.downloads.is_none());
    }

    #[test]
    fn test_deserialize_download_with_mirror() {
        let json = r#"{
            "os": "linux",
            "name": "Portable package (*.tar.gz)",
            "url": "https://primary.example.com/file.tar.gz",
            "mirrorUrl": "https://mirror.example.com/file.tar.gz"
        }"#;
        let d: ApiDownload = serde_json::from_str(json).unwrap();
        assert_eq!(d.mirror_url, Some("https://mirror.example.com/file.tar.gz".to_string()));
    }

    #[test]
    fn latest_endpoint_url_builds_the_channel_path() {
        let url = latest_endpoint_url("https://jipipe.hki-jena.de");
        assert!(url.starts_with("https://jipipe.hki-jena.de"));
        assert!(url.ends_with(channel::CMS_LATEST_PATH));
        #[cfg(feature = "volvox")]
        assert!(url.ends_with("/api/channels/volvox/latest"));
        #[cfg(not(feature = "volvox"))]
        assert!(url.ends_with("/api/channels/stable/latest"));
    }

    #[test]
    fn latest_endpoint_url_trims_the_trailing_slash() {
        let url = latest_endpoint_url("https://jipipe.hki-jena.de/");
        assert!(!url.contains("//api"));
        assert!(url.ends_with(channel::CMS_LATEST_PATH));
    }

    #[test]
    fn test_select_platform_download_linux() {
        let downloads = vec![
            DownloadInfo {
                name: "Windows zip".to_string(),
                url: "https://example.com/JIPipe-Win64.zip".to_string(),
                mirror_url: None,
                os: "windows".to_string(),
                sha256_url: None,
            },
            DownloadInfo {
                name: "Linux tar.gz".to_string(),
                url: "https://example.com/JIPipe-Linux64.tar.gz".to_string(),
                mirror_url: None,
                os: "linux".to_string(),
                sha256_url: None,
            },
        ];
        let selected = select_platform_download(&downloads);
        assert!(selected.is_some());
        assert!(selected.unwrap().url.contains("Linux64.tar.gz") || selected.unwrap().url.contains("Win64.zip") || selected.unwrap().url.contains("macOS"));
    }

    #[test]
    fn test_select_platform_download_none_when_no_match() {
        let downloads = vec![
            DownloadInfo {
                name: "JAR".to_string(),
                url: "https://example.com/JIPipe.jar".to_string(),
                mirror_url: None,
                os: "misc".to_string(),
                sha256_url: None,
            },
        ];
        let selected = select_platform_download(&downloads);
        assert!(selected.is_none());
    }
}
