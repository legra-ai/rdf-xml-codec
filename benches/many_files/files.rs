//! The generated files, removed when dropped.

use std::path::PathBuf;

use crate::corpus::Corpus;

/// One generated file and its length, as a directory scan reports it.
pub struct Document {
    pub path: PathBuf,
    pub length: u64,
}

impl Document {
    fn write(path: PathBuf, content: &[u8]) -> Self {
        std::fs::write(&path, content).expect("writable file");
        Self {
            path,
            length: content.len() as u64,
        }
    }
}

/// A directory of tiny files and one huge one.
pub struct Files {
    directory: PathBuf,
    tiny: Vec<Document>,
    huge: Document,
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
                Document::write(path, &documents[index * 7 % 11])
            })
            .collect();
        let huge = Document::write(directory.join("huge.rdf"), &Corpus::generate(huge_records));
        Self {
            directory,
            tiny,
            huge,
        }
    }

    /// The tiny files.
    pub fn tiny(&self) -> Vec<&Document> {
        self.tiny.iter().collect()
    }

    /// The huge file first, then the tiny ones.
    pub fn mixed(&self) -> Vec<&Document> {
        std::iter::once(&self.huge).chain(self.tiny()).collect()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        // A leftover temporary directory harms no result.
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
