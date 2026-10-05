use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
    pub speed_bps: f64,
}

/// Estimates the download speed in bytes/second over a sliding 3-second
/// window. Feeding it monotonically increasing timestamps and cumulative
/// byte counts yields a stable rate that reacts to speed changes within a
/// few seconds and recovers from stalls.
#[derive(Debug, Default)]
pub struct SpeedTracker {
    samples: Vec<(f64, u64)>,
}

impl SpeedTracker {
    pub fn new() -> Self {
        Self {
            samples: Vec::new(),
        }
    }

    /// Record `cumulative` bytes downloaded at time `t` (seconds since
    /// start) and return the average speed over the recent window.
    pub fn record(&mut self, t: f64, cumulative: u64) -> f64 {
        const WINDOW_SECS: f64 = 3.0;
        self.samples.retain(|(ts, _)| t - ts <= WINDOW_SECS);
        self.samples.push((t, cumulative));
        match self.samples.first() {
            Some((t0, b0)) if *t0 < t => (cumulative - b0) as f64 / (t - t0),
            _ => 0.0,
        }
    }
}

#[derive(Debug)]
pub struct DownloadResult {
    pub path: PathBuf,
    pub size: u64,
}

pub fn download_file(
    url: &str,
    dest: &Path,
    mut on_progress: impl FnMut(u64, u64, f64),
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
    let start = std::time::Instant::now();
    let mut speed_tracker = SpeedTracker::new();
    // Report progress at most ~10 times/second so the GUI stays smooth
    // without flooding the message channel.
    const REPORT_INTERVAL: std::time::Duration =
        std::time::Duration::from_millis(100);
    // Start in the past so the first chunk is reported immediately.
    let mut last_report = start - REPORT_INTERVAL;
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
        let now = std::time::Instant::now();
        if now - last_report >= REPORT_INTERVAL {
            last_report = now;
            let elapsed = now.duration_since(start).as_secs_f64();
            let speed = speed_tracker.record(elapsed, downloaded);
            on_progress(downloaded, total, speed);
        }
    }
    // Final report so the GUI reaches 100% before the state switches to
    // "Installing..." (covers fast downloads that finish between the
    // throttled reports).
    let elapsed = start.elapsed().as_secs_f64();
    let speed = speed_tracker.record(elapsed, downloaded);
    on_progress(downloaded, total, speed);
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
    mut on_progress: impl FnMut(u64, u64, f64),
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
    fn test_speed_tracker_constant_rate() {
        let mut tracker = SpeedTracker::new();
        let mut speed = 0.0;
        // Simulate a steady 1000 B/s download, reported every 0.5 s
        for i in 1..=6 {
            speed = tracker.record(i as f64 * 0.5, i as u64 * 500);
        }
        assert!(
            (speed - 1000.0).abs() < 1.0,
            "expected ~1000 B/s, got {}",
            speed
        );
    }

    #[test]
    fn test_speed_tracker_needs_two_samples() {
        let mut tracker = SpeedTracker::new();
        // A single sample at t=0 cannot yield a rate (no elapsed time).
        assert_eq!(tracker.record(0.0, 0), 0.0);
        // Two samples at distinct timestamps yield the delta rate.
        let speed = tracker.record(0.5, 500);
        assert!(
            (speed - 1000.0).abs() < 1.0,
            "expected ~1000 B/s, got {}",
            speed
        );
    }

    #[test]
    fn test_speed_tracker_window_drops_old_samples() {
        let mut tracker = SpeedTracker::new();
        tracker.record(0.0, 1000);
        tracker.record(1.0, 2000);
        // Long pause: old samples fall out of the 3 s window
        assert_eq!(tracker.record(10.0, 2100), 0.0);
        // Recovers from the fresh window
        let speed = tracker.record(10.5, 2350);
        assert!(
            (speed - 500.0).abs() < 1.0,
            "expected ~500 B/s, got {}",
            speed
        );
    }

    #[test]
    fn test_speed_tracker_reacts_to_speed_change() {
        let mut tracker = SpeedTracker::new();
        // Slow start (100 B/s)
        for i in 1..=6 {
            tracker.record(i as f64 * 0.5, i as u64 * 50);
        }
        // Suddenly fast (2000 B/s)
        let mut speed = 0.0;
        for i in 1..=12 {
            speed = tracker.record(3.0 + i as f64 * 0.5, 300 + i as u64 * 1000);
        }
        // After the slow samples left the window, speed should reflect the new rate
        assert!(
            speed > 1500.0,
            "expected speed to climb towards 2000 B/s, got {}",
            speed
        );
    }

    #[test]
    fn test_download_progress_clone() {
        let p1 = DownloadProgress {
            downloaded: 100,
            total: 1000,
            speed_bps: 512.5,
        };
        let p2 = p1.clone();
        assert_eq!(p1.downloaded, p2.downloaded);
        assert_eq!(p1.total, p2.total);
        assert_eq!(p1.speed_bps, p2.speed_bps);
    }

    /// Minimal check that a byte window ends with `CRLF CRLF`.
    fn ends_with_headers(buf: &[u8]) -> bool {
        buf.len() >= 4
            && buf[buf.len() - 4..] == [b'\r', b'\n', b'\r', b'\n']
    }

    #[test]
    fn test_download_file_reports_total_speed_and_final() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let body = vec![0u8; 256 * 1024];
        let body_len = body.len();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // Read until the end of the request headers.
            let mut buf = [0u8; 1024];
            let mut headers: Vec<u8> = Vec::new();
            while !ends_with_headers(&headers) {
                let n = stream.read(&mut buf).unwrap();
                headers.extend_from_slice(&buf[..n]);
            }
            let mut resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
            // Stream in 8 chunks with 60 ms gaps (~500 ms total) so that
            // several throttled progress reports fire while data is still
            // arriving, giving the speed tracker real time deltas.
            let chunk = body.len() / 8;
            for c in 0..8 {
                stream.write_all(&body[c * chunk..(c + 1) * chunk]).unwrap();
                stream.flush().unwrap();
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
        });

        let dest = std::env::temp_dir().join(format!(
            "jipipe-dl-test-{}-{}.bin",
            std::process::id(),
            addr
        ));
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut seen: Vec<(u64, u64, f64)> = Vec::new();
        let result = download_file(
            &format!("http://{}/", addr),
            &dest,
            |d, t, s| seen.push((d, t, s)),
            &cancel,
        )
        .unwrap();
        let _ = std::fs::remove_file(&dest);

        assert_eq!(result.size, body_len as u64);
        assert!(!seen.is_empty());
        // Every report carries the Content-Length total.
        assert!(seen.iter().all(|(_, t, _)| *t == body_len as u64));
        // At least one report has a positive speed.
        assert!(seen.iter().any(|(_, _, s)| *s > 0.0));
        // The final report accounts for the whole file, so the GUI
        // shows 100% before switching to the extracting state.
        assert_eq!(seen.last().unwrap().0, body_len as u64);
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
