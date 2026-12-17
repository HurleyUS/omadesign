//! Bounded reads, file fingerprinting, and atomic file replacement.

use std::path::Path;

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = parent.join(format!(
        ".omadesign-export-{}-{}.tmp",
        std::process::id(),
        crate::id::next_id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        std::fs::rename(&temp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

pub fn palette_bytes(path: &Path) -> Result<Option<(Vec<u8>, u64)>, String> {
    use std::{
        hash::{Hash, Hasher},
        io::Read,
    };
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not read {}: {e}", path.display())),
    };
    let mut data = Vec::new();
    file.take(crate::palette::MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    if data.len() > crate::palette::MAX_FILE_BYTES {
        return Err("Palette file is larger than 4 MiB".into());
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    Ok(Some((data, h.finish())))
}

pub fn file_stamp(path: &Path) -> Result<Option<u64>, String> {
    Ok(palette_bytes(path)?.map(|(_, stamp)| stamp))
}
