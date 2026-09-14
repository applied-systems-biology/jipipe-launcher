use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

pub fn extract(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let path_str = archive_path.to_string_lossy().to_lowercase();
    if path_str.ends_with(".zip") {
        extract_zip(archive_path, dest)
    } else if path_str.ends_with(".tar.gz") || path_str.ends_with(".tgz") {
        extract_tar_gz(archive_path, dest)
    } else {
        Err(format!(
            "Unknown archive format: {:?} (expected .zip, .tar.gz, or .tgz)",
            archive_path
        ))
    }
}

fn extract_zip(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("Failed to open zip {:?}: {}", archive_path, e))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| format!("Failed to read zip archive: {}", e))?;
    std::fs::create_dir_all(dest)
        .map_err(|e| format!("Failed to create destination directory {:?}: {}", dest, e))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Failed to read zip entry {}: {}", i, e))?;
        let outpath = match entry.enclosed_name() {
            Some(path) => dest.join(path),
            None => continue,
        };
        if entry.is_dir() {
            std::fs::create_dir_all(&outpath)
                .map_err(|e| format!("Failed to create directory {:?}: {}", outpath, e))?;
        } else {
            if let Some(parent) = outpath.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create parent directory: {}", e))?;
            }
            let mut outfile = File::create(&outpath)
                .map_err(|e| format!("Failed to create file {:?}: {}", outpath, e))?;
            io::copy(&mut entry, &mut outfile)
                .map_err(|e| format!("Failed to extract file {:?}: {}", outpath, e))?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(mode) = entry.unix_mode() {
                std::fs::set_permissions(&outpath, std::fs::Permissions::from_mode(mode))
                    .ok();
            }
        }
    }
    Ok(())
}

fn extract_tar_gz(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("Failed to open tar.gz {:?}: {}", archive_path, e))?;
    let gz = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(gz);
    std::fs::create_dir_all(dest)
        .map_err(|e| format!("Failed to create destination directory {:?}: {}", dest, e))?;
    archive
        .unpack(dest)
        .map_err(|e| format!("Failed to extract tar.gz: {}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_extract_unknown_format() {
        let result = extract(Path::new("file.rar"), Path::new("/tmp/out"));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Unknown archive format"));
    }

    #[test]
    fn test_extract_zip_creates_files() {
        let zip_path = std::env::temp_dir().join("test_archive.zip");
        let extract_dir = std::env::temp_dir().join("test_extract_zip");

        // Clean up from previous runs
        let _ = std::fs::remove_file(&zip_path);
        let _ = std::fs::remove_dir_all(&extract_dir);

        // Create a test zip
        {
            let file = File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options =
                zip::write::SimpleFileOptions::default();
            zip.start_file("test.txt", options).unwrap();
            zip.write_all(b"hello world").unwrap();
            zip.start_file("dir/nested.txt", options).unwrap();
            zip.write_all(b"nested content").unwrap();
            zip.finish().unwrap();
        }

        extract(&zip_path, &extract_dir).unwrap();

        let content = std::fs::read_to_string(extract_dir.join("test.txt")).unwrap();
        assert_eq!(content, "hello world");

        let nested = std::fs::read_to_string(extract_dir.join("dir/nested.txt")).unwrap();
        assert_eq!(nested, "nested content");

        // Cleanup
        let _ = std::fs::remove_file(&zip_path);
        let _ = std::fs::remove_dir_all(&extract_dir);
    }

    #[test]
    fn test_extract_tar_gz_creates_files() {
        let tar_path = std::env::temp_dir().join("test_archive.tar.gz");
        let extract_dir = std::env::temp_dir().join("test_extract_targz");

        // Clean up from previous runs
        let _ = std::fs::remove_file(&tar_path);
        let _ = std::fs::remove_dir_all(&extract_dir);

        // Create a test tar.gz
        {
            let tar_file = File::create(&tar_path).unwrap();
            let gz_encoder = flate2::write::GzEncoder::new(
                tar_file,
                flate2::Compression::default(),
            );
            let mut tar_builder = tar::Builder::new(gz_encoder);
            let mut header = tar::Header::new_gnu();
            header.set_path("test.txt").unwrap();
            header.set_size(5);
            header.set_mode(0o644);
            header.set_cksum();
            tar_builder.append(&header, &b"hello"[..]).unwrap();
            tar_builder.finish().unwrap();
        }

        extract(&tar_path, &extract_dir).unwrap();

        let content = std::fs::read_to_string(extract_dir.join("test.txt")).unwrap();
        assert_eq!(content, "hello");

        // Cleanup
        let _ = std::fs::remove_file(&tar_path);
        let _ = std::fs::remove_dir_all(&extract_dir);
    }
}
