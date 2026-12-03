//! An in-memory tree of output files, and the one thin layer that writes it to disk.
//!
//! Every back-end pass returns a [`FileTree`] instead of touching the filesystem, so output can
//! be compared byte for byte in tests (seed reproducibility) and written in a single step.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::Path;

/// Files keyed by `/`-separated relative path, sorted (deterministic write order).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileTree {
    files: BTreeMap<String, Vec<u8>>,
}

impl FileTree {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add or replace a file. Panics on an absolute path or one with `..`/empty segments
    /// (paths are built by the compiler, never taken from user input unchecked).
    pub fn insert(&mut self, path: &str, contents: impl Into<Vec<u8>>) {
        assert!(is_clean_relative(path), "bad output path {path:?}");
        self.files.insert(path.to_string(), contents.into());
    }

    /// Add every file of `other` under `prefix/`.
    pub fn mount(&mut self, prefix: &str, other: FileTree) {
        for (p, c) in other.files {
            self.insert(&format!("{prefix}/{p}"), c);
        }
    }

    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.files.iter().map(|(p, c)| (p.as_str(), c.as_slice()))
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Write every file below `dir`, creating directories as needed.
    pub fn write_into(&self, dir: &Path) -> io::Result<()> {
        for (p, c) in &self.files {
            let full = dir.join(p);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(full, c)?;
        }
        Ok(())
    }

    /// Write the tree as the complete contents of `dir`, replacing an earlier output there.
    ///
    /// To avoid deleting anything else, an existing non-empty `dir` is only cleared if it
    /// contains `marker` (e.g. `level.dat` for a world folder we wrote before), or nothing but
    /// what a failed build leaves there ([`FAILED_BUILD_FILES`]).
    pub fn replace_dir(&self, dir: &Path, marker: &str) -> Result<(), ReplaceError> {
        if dir.exists() {
            let mut empty = true;
            let mut failed_build = true;
            for entry in std::fs::read_dir(dir)? {
                empty = false;
                let name = entry?.file_name();
                failed_build &= FAILED_BUILD_FILES.iter().any(|f| name == *f);
            }
            if !empty {
                if !failed_build && !dir.join(marker).is_file() {
                    return Err(ReplaceError::NotOurs {
                        dir: dir.display().to_string(),
                        marker: marker.to_string(),
                    });
                }
                std::fs::remove_dir_all(dir)?;
            }
        }
        std::fs::create_dir_all(dir)?;
        self.write_into(dir)?;
        Ok(())
    }
}

fn is_clean_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

/// What a build that fails writes into its output folder (`layout::crossing`'s picture).
const FAILED_BUILD_FILES: [&str; 1] = ["self_intersection.png"];

/// Why [`FileTree::replace_dir`] refused or failed.
#[derive(Debug)]
pub enum ReplaceError {
    /// The directory has files but no marker: probably not an earlier output.
    NotOurs {
        dir: String,
        marker: String,
    },
    Io(io::Error),
}

impl From<io::Error> for ReplaceError {
    fn from(e: io::Error) -> Self {
        ReplaceError::Io(e)
    }
}

impl fmt::Display for ReplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplaceError::NotOurs { dir, marker } => write!(
                f,
                "refusing to overwrite `{dir}`: it is not empty and has no `{marker}`, so it does not look like an earlier output; pick a new or empty directory"
            ),
            ReplaceError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ReplaceError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_prefixes_paths_and_keeps_them_sorted() {
        let mut inner = FileTree::new();
        inner.insert("b.txt", "b");
        inner.insert("a/x.txt", "x");
        let mut t = FileTree::new();
        t.insert("z.txt", "z");
        t.mount("pack", inner);
        let paths: Vec<&str> = t.paths().collect();
        assert_eq!(paths, ["pack/a/x.txt", "pack/b.txt", "z.txt"]);
    }

    #[test]
    #[should_panic(expected = "bad output path")]
    fn parent_segments_are_rejected() {
        FileTree::new().insert("a/../b", "");
    }

    #[test]
    fn replace_dir_refuses_foreign_directories() {
        let dir = std::env::temp_dir().join(format!("rml-files-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("precious.txt"), "keep").unwrap();
        let mut t = FileTree::new();
        t.insert("level.dat", "new");
        assert!(matches!(
            t.replace_dir(&dir, "level.dat"),
            Err(ReplaceError::NotOurs { .. })
        ));
        assert!(dir.join("precious.txt").exists());
        // A directory holding the marker is replaced completely.
        std::fs::write(dir.join("level.dat"), "old").unwrap();
        t.replace_dir(&dir, "level.dat").unwrap();
        assert!(!dir.join("precious.txt").exists());
        assert_eq!(std::fs::read(dir.join("level.dat")).unwrap(), b"new");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The picture a failed build wrote doesn't stop the next one from writing there.
    #[test]
    fn replace_dir_takes_what_a_failed_build_left() {
        let dir = std::env::temp_dir().join(format!("rml-files-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("self_intersection.png"), "picture").unwrap();
        let mut t = FileTree::new();
        t.insert("level.dat", "new");
        t.replace_dir(&dir, "level.dat").unwrap();
        assert!(!dir.join("self_intersection.png").exists());
        std::fs::write(dir.join("self_intersection.png"), "picture").unwrap();
        std::fs::remove_file(dir.join("level.dat")).unwrap();
        std::fs::write(dir.join("precious.txt"), "keep").unwrap();
        assert!(t.replace_dir(&dir, "level.dat").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
