// Files as the compiler reads them. On a computer that's the disk. In the
// browser build (wasm32, see web.rs) there's no disk: the files are kept
// in memory, put there by the page before it asks for a build.

use std::io;
use std::path::{Path, PathBuf};

#[cfg(target_arch = "wasm32")]
static FILES: std::sync::Mutex<Vec<(PathBuf, String)>> = std::sync::Mutex::new(Vec::new());

/// Puts a file in memory (replacing one at the same path).
#[cfg(target_arch = "wasm32")]
pub fn add(path: &str, text: String) {
    let p = tidy(Path::new(path));
    let mut files = FILES.lock().unwrap();
    files.retain(|f| f.0 != p);
    files.push((p, text));
}

/// Forgets every file whose path doesn't start with `keep`.
#[cfg(target_arch = "wasm32")]
pub fn clear_except(keep: &str) {
    FILES.lock().unwrap().retain(|f| f.0.starts_with(keep));
}

/// The path with its `.` and `..` worked out.
#[cfg(target_arch = "wasm32")]
fn tidy(p: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::Normal(n) => out.push(n),
            _ => {}
        }
    }
    out
}

#[cfg(target_arch = "wasm32")]
pub fn read(p: &Path) -> io::Result<Vec<u8>> {
    let p = tidy(p);
    match FILES.lock().unwrap().iter().find(|f| f.0 == p) {
        Some(f) => Ok(f.1.clone().into_bytes()),
        None => Err(io::Error::new(io::ErrorKind::NotFound, "there's no such file")),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn is_file(p: &Path) -> bool {
    let p = tidy(p);
    FILES.lock().unwrap().iter().any(|f| f.0 == p)
}

#[cfg(target_arch = "wasm32")]
pub fn canonicalize(p: &Path) -> io::Result<PathBuf> {
    let t = tidy(p);
    let files = FILES.lock().unwrap();
    if files.iter().any(|f| f.0 == t || f.0.starts_with(&t)) {
        Ok(t)
    } else {
        Err(io::Error::new(io::ErrorKind::NotFound, "there's no such file"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read(p: &Path) -> io::Result<Vec<u8>> {
    std::fs::read(p)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn is_file(p: &Path) -> bool {
    p.is_file()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn canonicalize(p: &Path) -> io::Result<PathBuf> {
    std::fs::canonicalize(p)
}
