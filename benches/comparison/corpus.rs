//! The generated RDF/XML catalogue every subject processes.

use std::fmt::Write as _;
use std::num::NonZeroUsize;
use std::sync::Arc;

use iri_rfc3987::Iri;
use rdf_xml_codec::Config;

/// Base IRI of the catalogue document.
pub const BASE: &str = "https://example.org/catalogue";

/// A product catalogue with absolute IRIs (not every competitor resolves
/// `xml:base`), typed nodes, language-tagged and datatyped
/// literals, resource references and nested blank nodes.
pub struct Corpus {
    text: Arc<[u8]>,
}

impl Corpus {
    /// Records in the full benchmark corpus.
    const FULL_RECORDS: usize = 20_000;
    /// Records in the smoke corpus that `cargo test` runs.
    const SMOKE_RECORDS: usize = 25;

    /// The corpus for the selected mode.
    pub fn new(full: bool) -> Self {
        let records = if full {
            Self::FULL_RECORDS
        } else {
            Self::SMOKE_RECORDS
        };
        Self {
            text: Self::generate(records).into(),
        }
    }

    /// The serialized document.
    pub fn text(&self) -> &[u8] {
        &self.text
    }

    /// The document as a shared buffer, for readers that need `'static` input.
    pub fn shared(&self) -> Arc<[u8]> {
        Arc::clone(&self.text)
    }

    /// The configuration our reader uses for this document.
    pub fn config(&self) -> Config {
        let iri = |value: &str| Iri::parse_owned(value.to_owned()).expect("valid IRI");
        Config::new(
            iri("urn:bench:scope"),
            iri(BASE),
            NonZeroUsize::new(self.text.len()).expect("non-empty corpus"),
        )
    }

    /// The catalogue document of `records` products.
    pub fn generate(records: usize) -> Vec<u8> {
        let mut xml = String::from(concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"\n",
            "  xmlns:schema=\"http://schema.org/\"\n",
            "  xmlns:dc=\"http://purl.org/dc/terms/\"\n",
            "  xml:base=\"https://example.org/catalogue\">\n",
        ));
        for index in 0..records {
            write!(
                xml,
                concat!(
                    "  <schema:Product rdf:about=\"{base}#product-{index}\">\n",
                    "    <schema:name xml:lang=\"en\">Product number {index}</schema:name>\n",
                    "    <schema:name xml:lang=\"nl\">Product nummer {index}</schema:name>\n",
                    "    <dc:identifier>SKU-{index:08}</dc:identifier>\n",
                    "    <schema:description>A durable item &amp; its accessories, ",
                    "catalogued as entry {index}.</schema:description>\n",
                    "    <schema:manufacturer rdf:resource=\"{base}#maker-{maker}\"/>\n",
                    "    <schema:offers>\n",
                    "      <schema:Offer>\n",
                    "        <schema:price ",
                    "rdf:datatype=\"http://www.w3.org/2001/XMLSchema#decimal\">",
                    "{price}.99</schema:price>\n",
                    "        <schema:priceCurrency>EUR</schema:priceCurrency>\n",
                    "      </schema:Offer>\n",
                    "    </schema:offers>\n",
                    "  </schema:Product>\n",
                ),
                base = BASE,
                index = index,
                maker = index % 97,
                price = index % 500,
            )
            .expect("writing to a String cannot fail");
        }
        xml.push_str("</rdf:RDF>\n");
        xml.into_bytes()
    }
}
