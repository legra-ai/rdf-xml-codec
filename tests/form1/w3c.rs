//! The documents of the W3C tests keep their graph.

use std::path::Path;

use super::support::Document;

fn documents(folder: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            documents(&path, found);
        } else if path.extension().is_some_and(|it| it == "rdf") {
            found.push(path);
        }
    }
}

#[tokio::test]
async fn every_valid_document_keeps_its_graph() {
    let mut found = Vec::new();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c");
    documents(&folder, &mut found);
    found.sort();
    let mut count = 0;
    for path in found {
        let name = path.display();
        let source = std::fs::read_to_string(&path).unwrap();
        let Ok(mut document) = Document::read(&source).await else {
            continue;
        };
        let written = match document.form_1().await {
            Ok(written) => written,
            Err(error) => panic!("{name}: {error}"),
        };
        let read = Document::read(&written).await.unwrap();
        assert_eq!(
            read.fingerprint(),
            document.fingerprint(),
            "{name}\n{written}"
        );
        assert_eq!(read.form_1().await.unwrap(), written, "{name}");
        document.triples.reverse();
        assert_eq!(document.form_1().await.unwrap(), written, "{name}");
        count += 1;
    }
    println!("{count} documents");
    assert!(count >= 150, "{count}");
}
