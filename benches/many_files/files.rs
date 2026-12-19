//! The generated files, removed when dropped.

use std::path::{Path, PathBuf};

use crate::corpus::Corpus;

/// A directory of tiny files and one huge one.
pub struct Files {
    directory: PathBuf,
    tiny: Vec<PathBuf>,
    huge: PathBuf,
}

impl Files {
    /// Writes `tiny` files of 1 to 11 catalogue records, about 1 to 10 KB,
    /// and one of `huge_records` records.
    pub fn generate(tiny: usize, huge_records: usize) -> Self {
        let directory =
            std::env::temp_dir().join(format!("rdf-xml-codec-many-files-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("writable temporary directory");
        // A stride coprime to the sizes mixes them.
        let documents: Vec<Vec<u8>> = (0..11).map(|size| Corpus::generate(size + 1)).collect();
        let tiny = (0..tiny)
            .map(|index| {
                let path = directory.join(format!("{index:05}.rdf"));
                std::fs::write(&path, &documents[index * 7 % 11]).expect("writable file");
                path
            })
            .collect();
        let huge = directory.join("huge.rdf");
        std::fs::write(&huge, Corpus::generate(huge_records)).expect("writable file");
        Self {
            directory,
            tiny,
            huge,
        }
    }

    /// The tiny files.
    pub fn tiny(&self) -> Vec<&Path> {
        self.tiny.iter().map(PathBuf::as_path).collect()
    }

    /// The huge file first, then the tiny ones.
    pub fn mixed(&self) -> Vec<&Path> {
        std::iter::once(self.huge.as_path())
            .chain(self.tiny())
            .collect()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        // A leftover temporary directory harms no result.
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
