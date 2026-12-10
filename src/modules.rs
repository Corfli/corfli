// Modules: Corfli code that `corfli add <name>` copies into a project's
// modules/ folder, where it's the project's own to read and change.
// `include modules/<name>` finds it from any file below that folder.
//
// The modules corfli knows come inside the corfli binary (the modules/
// folder of its source), so adding one needs no network.

use std::fs;
use std::path::{Path, PathBuf};

/// A module that comes with corfli: its name and its files.
pub struct Module {
    pub name: &'static str,
    pub files: &'static [(&'static str, &'static str)],
}

// A module's files: its own (name.cfl, first), its example, and any more.
macro_rules! module {
    ($name:literal $(, $more:literal)*) => {
        Module {
            name: $name,
            files: &[
                (concat!($name, ".cfl"), include_str!(concat!("../modules/", $name, "/", $name, ".cfl"))),
                ("example.cfl", include_str!(concat!("../modules/", $name, "/example.cfl"))),
                $(($more, include_str!(concat!("../modules/", $name, "/", $more))),)*
            ],
        }
    };
}

pub const BUILTIN: &[Module] = &[
    module!("config"),
    module!("corgame", "x11.cfl", "win32.cfl", "fbdev.cfl"),
    module!("csv"),
    module!("gui", "font.cfl", "x11.cfl", "win32.cfl", "bytes.cfl"),
    module!("hash", "cipher.cfl"),
    module!("http", "tls.cfl", "x509.cfl", "big.cfl"),
    module!("numbers"),
    module!("protocols"),
    module!("sockets", "socks.cfl"),
    module!("stats"),
    module!("table"),
    module!("text"),
    module!("regex"),
];

/// The modules a module includes (added along with it).
pub fn needs(name: &str) -> &'static [&'static str] {
    match name {
        "http" => &["sockets", "hash"],
        "protocols" => &["sockets", "http", "hash"],
        _ => &[],
    }
}

pub fn builtin(name: &str) -> Option<&'static Module> {
    BUILTIN.iter().find(|m| m.name == name)
}

impl Module {
    /// The one-line description: the first comment line, after "name: ".
    pub fn about(&self) -> &'static str {
        let first = self.files[0].1.lines().next().unwrap_or("");
        let first = first.trim_start_matches('/').trim();
        let about = first.split_once(": ").map(|(_, rest)| rest).unwrap_or(first);
        about.strip_suffix('.').unwrap_or(about)
    }
}

/// Where `include p` in a file in `dir` points: `p` (`.cfl` added if it
/// has no extension, or `p/<last part>.cfl` for a folder like a module's)
/// next to the file; and for `modules/...`, in the modules/ folder of the
/// file's folder or the nearest folder above it that has one. Err: the
/// path it looked for first.
pub fn resolve(dir: &Path, p: &str) -> Result<PathBuf, PathBuf> {
    let rel = p.replace('\\', "/");
    let tries = |base: &Path| -> Vec<PathBuf> {
        let mut v = vec![];
        if Path::new(&rel).extension().is_some() {
            v.push(base.join(&rel));
        } else {
            v.push(base.join(format!("{}.cfl", rel)));
            if let Some(last) = rel.rsplit('/').next().filter(|l| !l.is_empty()) {
                v.push(base.join(&rel).join(format!("{}.cfl", last)));
            }
        }
        v
    };
    let first = tries(dir);
    if let Some(f) = first.iter().find(|f| crate::vfs::is_file(f)) {
        return Ok(f.clone());
    }
    if rel.starts_with("modules/") {
        let mut up = dir.to_path_buf();
        while up.pop() {
            if let Some(f) = tries(&up).into_iter().find(|f| crate::vfs::is_file(f)) {
                return Ok(f);
            }
        }
    }
    Err(first[0].clone())
}

/// For "can't find modules/x": how to get it.
pub fn missing_hint(p: &str) -> Option<String> {
    let rel = p.replace('\\', "/");
    let name = rel.strip_prefix("modules/")?.split('/').next()?;
    let name = name.strip_suffix(".cfl").unwrap_or(name);
    Some(match builtin(name) {
        Some(_) => format!("add it to the project: corfli add {}", name),
        None => format!("there's no module named {} here (corfli add lists the ones that come with corfli)", name),
    })
}

/// The folder modules go in: modules/ next to corfli.toml (here or above),
/// else in the current folder.
pub fn folder() -> PathBuf {
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut dir = here.clone();
    loop {
        if dir.join("corfli.toml").is_file() {
            return dir.join("modules");
        }
        if !dir.pop() {
            return here.join("modules");
        }
    }
}

/// What `corfli search` without a word prints.
pub const SEARCH_HELP: &str = "\
Finds modules by their name or by what they do.

Usage: corfli search <word>

  corfli search tab        modules with \"tab\" in their name or description
  corfli search \"\"         every module
  corfli add <name>        then copies one into modules/
";

/// The modules whose name or description has `word` in it (any case):
/// names starting with it first, then names with it, then descriptions.
pub fn search(word: &str) -> Vec<&'static Module> {
    let w = word.to_lowercase();
    let mut hits: Vec<(u8, &'static Module)> = vec![];
    for m in BUILTIN {
        let rank = if m.name.starts_with(&w) {
            0
        } else if m.name.contains(&w) {
            1
        } else if m.about().to_lowercase().contains(&w) {
            2
        } else {
            continue;
        };
        hits.push((rank, m));
    }
    hits.sort_by_key(|h| (h.0, h.1.name));
    hits.into_iter().map(|h| h.1).collect()
}

/// What `corfli add` without a name prints.
pub fn list() -> String {
    let mut s = String::from("Modules that come with corfli (corfli add <name> copies one into modules/):\n\n");
    for m in BUILTIN {
        s.push_str(&format!("  {:<10} {}\n", m.name, m.about()));
    }
    s.push_str("\nA folder of your own works too: corfli add path/to/folder\n");
    s
}

/// The files to add for `what`: a module that comes with corfli, or a
/// folder (its .cfl files, the module named after the folder).
pub fn source(what: &str) -> Result<(String, Vec<(String, String)>), String> {
    if let Some(m) = builtin(what) {
        return Ok((m.name.to_string(), m.files.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect()));
    }
    let dir = Path::new(what);
    if dir.is_dir() {
        let name = dir
            .canonicalize()
            .ok()
            .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
            .ok_or_else(|| format!("can't tell the name of the folder {}", what))?;
        let mut files = vec![];
        let rd = fs::read_dir(dir).map_err(|e| format!("can't read {}: {}", what, e))?;
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && p.extension().is_some_and(|x| x == "cfl") {
                let text = fs::read_to_string(&p).map_err(|e| format!("can't read {}: {}", p.display(), e))?;
                files.push((e.file_name().to_string_lossy().into_owned(), text));
            }
        }
        if !files.iter().any(|(n, _)| *n == format!("{}.cfl", name)) {
            return Err(format!("{} has no {}.cfl, the file a module starts with", what, name));
        }
        files.sort();
        return Ok((name, files));
    }
    let mut msg = format!("there's no module named `{}`", what);
    let near = BUILTIN.iter().map(|m| m.name).filter(|n| close(n, what)).collect::<Vec<_>>();
    if let Some(n) = near.first() {
        msg.push_str(&format!("\n  did you mean `{}`?", n));
    }
    msg.push_str("\n  corfli add lists the modules that come with corfli");
    Err(msg)
}

/// Is `a` a small typo away from `b`?
fn close(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + (a[i - 1] != b[j - 1]) as usize);
        }
        prev = cur;
    }
    prev[b.len()] <= 2
}

/// Does modules/<name> still hold exactly what corfli added? (None: corfli
/// doesn't know the module, so it can't tell.)
pub fn unchanged(dir: &Path, name: &str) -> Option<bool> {
    let m = builtin(name)?;
    // (out/ is what running its example built, not a change)
    let mut on_disk: Vec<String> = fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != "out").collect();
    on_disk.sort();
    let mut ours: Vec<String> = m.files.iter().map(|(n, _)| n.to_string()).collect();
    ours.sort();
    if on_disk != ours {
        return Some(false);
    }
    Some(m.files.iter().all(|(n, t)| fs::read_to_string(dir.join(n)).is_ok_and(|s| s == *t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_has_a_description() {
        for m in BUILTIN {
            assert!(!m.about().is_empty() && m.about() != m.files[0].1.lines().next().unwrap(), "{}", m.name);
        }
    }

    #[test]
    fn typos() {
        assert!(close("tabel", "table"));
        assert!(!close("json", "table"));
    }
}
