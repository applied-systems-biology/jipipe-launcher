use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
}

#[derive(Debug)]
pub struct DownloadResult {
    pub path: PathBuf,
    pub size: u64,
}

pub fn download_file(
    url: &str,
    dest: &Path,
    mut on_progress: impl FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<DownloadResult, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {}", e))?;
    let resp = client
        .get(url)
        .send()
        .map_err(|e| format!("Failed to download from {}: {}", url, e))?;
    if !resp.status().is_success() {
        return Err(format!("Download from {} returned HTTP {}", url, resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory {:?}: {}", parent, e))?;
    }
    let mut file = File::create(dest)
        .map_err(|e| format!("Failed to create file {:?}: {}", dest, e))?;
    let mut downloaded: u64 = 0;
    let mut reader = resp;
    let mut buffer = [0u8; 8192];
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = std::fs::remove_file(dest);
            return Err("Download cancelled".to_string());
        }
        let n = reader
            .read(&mut buffer)
            .map_err(|e| format!("Failed to read download stream: {}", e))?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])
            .map_err(|e| format!("Failed to write to file: {}", e))?;
        downloaded += n as u64;
        on_progress(downloaded, total);
    }
    let size = downloaded;
    file.flush()
        .map_err(|e| format!("Failed to flush file: {}", e))?;
    Ok(DownloadResult {
        path: dest.to_path_buf(),
        size,
    })
}

pub fn download_with_mirror(
    download_info: &crate::api::DownloadInfo,
    dest: &Path,
    mut on_progress: impl FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<DownloadResult, String> {
    match download_file(&download_info.url, dest, &mut on_progress, cancel) {
        Ok(result) => Ok(result),
        Err(primary_err) => {
            if let Some(mirror_url) = &download_info.mirror_url {
                eprintln!("Primary download failed ({}), trying mirror: {}", primary_err, mirror_url);
                download_file(mirror_url, dest, &mut on_progress, cancel)
            } else {
                Err(primary_err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_download_progress_clone() {
        let p1 = DownloadProgress { downloaded: 100, total: 1000 };
        let p2 = p1.clone();
        assert_eq!(p1.downloaded, p2.downloaded);
        assert_eq!(p1.total, p2.total);
    }

    #[test]
    fn test_download_result_has_path_and_size() {
        let result = DownloadResult {
            path: PathBuf::from("/tmp/file.zip"),
            size: 12345,
        };
        assert_eq!(result.path, PathBuf::from("/tmp/file.zip"));
        assert_eq!(result.size, 12345);
    }
}
