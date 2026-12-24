//! Reads, orders and writes documents.

use {
    iri_namespace::{BuiltInPrefixes, NameSyntax, PrefixBinding, PrefixResolver, PrefixSource},
    iri_rfc3987::Iri,
    rdf_canonical_form::{Comment, DocumentOrder, DocumentPlace, OrderingLimits, OrderingStage},
    rdf_structural_model::{BlankNodeId, Subject, Term, Triple},
    rdf_xml_codec::{
        Config, Error, Form1Error, Form1StartComments, Form1Writer, Omissions, RdfXmlReader,
    },
    sort_governor::{SorterConfig, SorterHandle, StaticPressure},
    std::{
        collections::{BTreeMap, hash_map::DefaultHasher},
        hash::{Hash, Hasher},
        num::NonZeroUsize,
        sync::Arc,
    },
    tokio::io::AsyncRead,
};

/// The statements and prefixes of a document.
#[derive(Clone)]
pub struct Document {
    pub triples: Vec<Triple>,
    pub prefixes: Vec<PrefixBinding>,
    pub omissions: Omissions,
    pub notes: Vec<(DocumentPlace, Comment)>,
}

impl Document {
    pub async fn read(source: &str) -> Result<Self, Error> {
        Self::read_from(source.as_bytes()).await
    }

    pub async fn read_from(source: impl AsyncRead + Unpin) -> Result<Self, Error> {
        let iri = |text: &str| Iri::parse_owned(text.to_owned()).unwrap();
        let limit = NonZeroUsize::new(16 * 1024 * 1024).unwrap();
        let config = Config::new(iri("urn:document"), iri("http://base.example/doc"), limit)
            .with_max_depth(NonZeroUsize::new(Form1Writer::MAX_DEPTH).unwrap())
            .with_declared_prefixes(limit);
        let mut reader = RdfXmlReader::new(source, config).with_comments(limit);
        let (mut triples, mut notes) = (Vec::new(), Vec::new());
        while let Some(triple) = reader.next_triple().await? {
            triples.push(triple);
            notes.append(&mut reader.take_comments());
        }
        notes.append(&mut reader.take_comments());
        let prefixes = reader.declared_prefixes();
        Ok(Self {
            prefixes: prefixes
                .map(|(label, iri)| PrefixBinding::new(label.clone(), iri.clone()))
                .filter(|it| NameSyntax::RdfXml.accepts_prefix(it.label()))
                .collect(),
            omissions: reader.omissions(),
            notes,
            triples,
        })
    }

    pub fn sorter() -> SorterHandle {
        SorterHandle::spawn(
            SorterConfig::default(),
            32,
            Arc::new(StaticPressure::new(64 * 1024 * 1024, 0)),
            std::env::temp_dir(),
        )
    }

    /// The document in form 1.
    pub async fn form_1(&self) -> Result<String, Form1Error> {
        let mut resolver = PrefixResolver::new();
        resolver.declare_all(PrefixSource::Document, self.prefixes.clone());
        resolver.declare_all(PrefixSource::BuiltIn, BuiltInPrefixes::bindings());
        let mut require = |namespace: &str| {
            resolver.require(&Iri::parse_owned(namespace.to_owned()).unwrap());
        };
        require(Form1Writer::RDF_NAMESPACE);
        let limits = OrderingLimits::default();
        let mut stage = OrderingStage::open(Self::sorter(), DocumentOrder::Form1, limits)
            .await
            .unwrap();
        for triple in &self.triples {
            Form1Writer::namespaces(triple, &mut require);
            stage.insert(triple.clone()).await.unwrap();
        }
        let (mut start, mut end) = (Vec::new(), Vec::new());
        for (place, comment) in &self.notes {
            let comment = comment.clone();
            match place {
                DocumentPlace::Graph(place) => {
                    let place = (**place).clone();
                    stage.comment(place, comment).await.unwrap();
                }
                DocumentPlace::End => end.push(comment),
                _ => start.push(comment),
            }
        }
        let prefixes = resolver.resolve().to_prefix_map();
        let mut writer = Form1Writer::new(&prefixes)?;
        let mut graph = stage.finish().await.unwrap();
        while let Some(tree) = graph.next_subject().await.unwrap() {
            writer.subject(&tree)?;
        }
        let mut stray = graph.take_stray_comments();
        stray.append(&mut end);
        for comment in &stray {
            writer.comment_at_end(comment)?;
        }
        writer.end();
        let body = writer.take();
        if start.is_empty() {
            assert_eq!(writer.comments(), self.notes.len() as u64);
            return Ok(writer.header()? + &body);
        }
        let mut top = Form1StartComments::new();
        let mut text = Form1Writer::DECLARATION.to_owned();
        for comment in &start {
            text += &top.add(comment)?;
        }
        text += top.end();
        assert_eq!(writer.comments() + top.comments(), self.notes.len() as u64);
        Ok(text + &writer.root()? + &body)
    }

    /// Equal for graphs that differ in blank node labels alone, and, but for
    /// contrived graphs, for no others. It shares no code with the writer.
    pub fn fingerprint(&self) -> Vec<u64> {
        let mut colors = BTreeMap::<String, u64>::new();
        for _ in 0..self.distinct().len().min(24) + 2 {
            let mut next = BTreeMap::<String, Vec<u64>>::new();
            for triple in &self.triples {
                let hash = Self::hash(triple, &colors);
                Self::nodes(triple, &mut |node, place| {
                    let mut hasher = DefaultHasher::new();
                    (hash, place).hash(&mut hasher);
                    next.entry(node.label().to_owned())
                        .or_default()
                        .push(hasher.finish());
                });
            }
            colors = next
                .into_iter()
                .map(|(node, mut hashes)| {
                    hashes.sort_unstable();
                    hashes.dedup();
                    let mut hasher = DefaultHasher::new();
                    hashes.hash(&mut hasher);
                    (node, hasher.finish())
                })
                .collect();
        }
        let mut hashes: Vec<_> = self
            .distinct()
            .iter()
            .map(|triple| Self::hash(triple, &colors))
            .collect();
        hashes.sort_unstable();
        hashes
    }

    fn distinct(&self) -> Vec<Triple> {
        let mut distinct = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for triple in &self.triples {
            if seen.insert(triple.clone()) {
                distinct.push(triple.clone());
            }
        }
        distinct
    }

    fn nodes(triple: &Triple, see: &mut dyn FnMut(&BlankNodeId<String>, u8)) {
        if let Subject::BlankNode(node) = triple.subject() {
            see(node, 0);
        }
        match triple.object() {
            Term::BlankNode(node) => see(node, 1),
            Term::Triple(nested) => Self::nodes(nested, &mut |node, at| see(node, at + 2)),
            _ => {}
        }
    }

    fn hash(triple: &Triple, colors: &BTreeMap<String, u64>) -> u64 {
        let color = |node: &BlankNodeId<String>| colors.get(node.label()).copied().unwrap_or(0);
        let mut hasher = DefaultHasher::new();
        match triple.subject() {
            Subject::BlankNode(node) => (0, color(node)).hash(&mut hasher),
            other => other.hash(&mut hasher),
        }
        triple.predicate().hash(&mut hasher);
        match triple.object() {
            Term::BlankNode(node) => (0, color(node)).hash(&mut hasher),
            Term::Triple(nested) => (1, Self::hash(nested, colors)).hash(&mut hasher),
            other => other.hash(&mut hasher),
        }
        hasher.finish()
    }
}
