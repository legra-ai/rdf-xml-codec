//! Bounded, asynchronous RDF/XML input.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;

use iri_rfc3987::{Iri, IriRef};
use quick_xml::events::{BytesStart, Event, attributes::Attribute};
use quick_xml::name::{NamespaceResolver, PrefixDeclaration, QName, ResolveResult};
use quick_xml::{NsReader, XmlVersion};
use rdf_structural_model::{
    BaseDirection, BlankNodeId, LanguageTag, Literal, Subject, Term, Triple,
};
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const RDF_FIRST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#first";
const RDF_REST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest";
const RDF_NIL: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const ITS: &str = "http://www.w3.org/2005/11/its";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const READ_AHEAD_BYTES: usize = 8192;

mod event_input;
mod xml_literal;
use event_input::EventInput;

/// RDF/XML grammar selected for an input document.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Syntax {
    Rdf11,
    #[default]
    Rdf12,
}

/// Lexical serialization of RDF/XML parse-type literals.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum XmlLiteralMode {
    /// Serialize the fragment with its inherited namespace bindings.
    #[default]
    PreserveNamespaces,
    /// Apply exclusive XML 1.0 canonicalization with comments and an empty prefix list.
    ExclusiveCanonical,
}

/// The document's blank node scope, initial base, and byte budget.
pub struct Config {
    scope: Iri<String>,
    base: Iri<String>,
    max_bytes: NonZeroUsize,
    max_event_bytes: usize,
    max_literal_bytes: usize,
    max_depth: usize,
    syntax: Syntax,
    xml_literals: XmlLiteralMode,
}

impl Config {
    pub const fn new(scope: Iri<String>, base: Iri<String>, max_bytes: NonZeroUsize) -> Self {
        Self {
            scope,
            base,
            max_bytes,
            max_event_bytes: 128 * 1024,
            max_literal_bytes: 1024 * 1024,
            max_depth: 64,
            syntax: Syntax::Rdf12,
            xml_literals: XmlLiteralMode::PreserveNamespaces,
        }
    }
    /// Select the grammar. By default RDF 1.2 extension rules apply.
    pub const fn with_syntax(mut self, syntax: Syntax) -> Self {
        self.syntax = syntax;
        self
    }

    /// Select the lexical serialization of parse-type XML literals.
    pub const fn with_xml_literals(mut self, mode: XmlLiteralMode) -> Self {
        self.xml_literals = mode;
        self
    }

    /// Set the per-event input budget and the decoded literal byte budget.
    pub const fn with_state_limits(
        mut self,
        max_event_bytes: NonZeroUsize,
        max_literal_bytes: NonZeroUsize,
    ) -> Self {
        self.max_event_bytes = max_event_bytes.get();
        self.max_literal_bytes = max_literal_bytes.get();
        self
    }

    /// Set the maximum number of open XML elements in the parser.
    pub const fn with_max_depth(mut self, max_depth: NonZeroUsize) -> Self {
        self.max_depth = max_depth.get();
        self
    }
}

/// A terminal read or sink failure.
#[derive(Debug, thiserror::Error)]
pub enum Error<E> {
    #[error("XML parsing failed: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("RDF/XML input I/O failed: {0}")]
    Io(std::sync::Arc<std::io::Error>),
    #[error("document exceeds the {limit}-byte input budget")]
    InputLimit { limit: usize },
    #[error("resolved rdf:ID values exceed the {limit}-byte document state budget")]
    IdLimit { limit: usize },
    #[error("XML event exceeds the {limit}-byte input budget")]
    EventLimit { limit: usize },
    #[error("RDF/XML lexical literal exceeds the {limit}-byte budget")]
    LiteralLimit { limit: usize },
    #[error("RDF/XML literal canonicalization failed: {0}")]
    XmlCanonical(#[from] rdf_reasoning::RdfXmlCanonicalError),
    #[error("RDF/XML input exceeds the {limit}-element nesting budget")]
    DepthLimit { limit: usize },
    #[error("unsupported RDF/XML construct: {0}")]
    Unsupported(&'static str),
    #[error("invalid RDF/XML: {0}")]
    Syntax(&'static str),
    #[error("triple consumer rejected a statement")]
    Sink(E),
}

#[derive(Clone)]
struct Context {
    base: Iri<String>,
    language: Option<LanguageTag>,
    rdf12: bool,
    triple_terms: bool,
    direction: Option<BaseDirection>,
}

#[derive(Default)]
struct Attributes {
    base: Option<String>,
    language: Option<String>,
    rdf_version: Option<String>,
    direction: Option<String>,
    its_version: Option<String>,
    about: Option<String>,
    node_id: Option<String>,
    id: Option<String>,
    annotation: Option<String>,
    annotation_node_id: Option<String>,
    resource: Option<String>,
    datatype: Option<String>,
    parse_type: Option<String>,
    properties: BTreeMap<String, String>,
}

enum Frame {
    Root(Context),
    Node {
        context: Context,
        subject: Subject,
        members: usize,
    },
    Property(Box<Property>),
    Collection(Box<Collection>),
    XmlLiteral(Box<XmlLiteral>),
    TripleTerm(Box<TripleTerm>),
}

#[derive(Default)]
struct StatementIdentity {
    reification: Option<Iri<String>>,
    annotation: Option<Subject>,
}

struct Property {
    identity: StatementIdentity,
    subject: Subject,
    predicate: Iri<String>,
    context: Context,
    datatype: Option<Iri<String>>,
    object: Option<Term>,
    text: String,
    nested_node: bool,
    attributes: BTreeMap<String, String>,
}

struct TripleTerm {
    subject: Subject,
    predicate: Iri<String>,
    context: Context,
}

struct XmlLiteral {
    emit: bool,
    subject: Subject,
    predicate: Iri<String>,
    identity: StatementIdentity,
    fragment: xml_literal::Fragment,
}

struct Collection {
    identity: StatementIdentity,
    subject: Subject,
    predicate: Iri<String>,
    context: Context,
    tail: Option<BlankNodeId>,
}

impl Collection {
    fn link<E>(&self, next: Term) -> Result<Triple, Error<E>> {
        let (subject, predicate) = match &self.tail {
            Some(tail) => (Subject::BlankNode(tail.clone()), iri(RDF_REST.to_owned())?),
            None => (self.subject.clone(), self.predicate.clone()),
        };
        Ok(Triple::new(subject, predicate, next))
    }
}

/// Read UTF-8 XML 1.0 RDF/XML and await the consumer for each triple.
///
/// The input budget includes all XML bytes. The tokenizer and decoded literal
/// each have separate budgets, defaulting to 128 KiB and 1 MiB respectively.
/// The element stack is bounded by the configured depth, defaulting to 64.
/// The source may read ahead by one 8 KiB buffer.
///
/// Dropping the future stops parsing. Previously accepted triples remain in
/// the caller's sink. Use a transactional sink if all-or-nothing is required.
pub async fn read<R, F, E>(source: R, config: &Config, sink: F) -> Result<(), Error<E>>
where
    R: AsyncRead + Unpin,
    F: AsyncFnMut(Triple) -> Result<(), E>,
{
    let limit = config.max_bytes.get();
    let mut reader = NsReader::from_reader(EventInput::new(BufReader::with_capacity(
        READ_AHEAD_BYTES,
        source.take((limit as u64).saturating_add(1)),
    )));
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().check_comments = true;
    let mut buffer = Vec::new();
    let mut frames = Vec::new();
    let mut sink = StatementSink {
        output: sink,
        captures: Vec::new(),
    };
    let mut root_found = false;
    let mut anonymous_nodes = 0_usize;
    let mut ids = BTreeSet::new();
    let mut id_bytes = 0;
    let mut declaration_seen = false;

    loop {
        reader.get_mut().begin(config.max_event_bytes);
        let event = reader.read_event_into_async(&mut buffer).await;
        if reader.buffer_position() > limit as u64
            || reader.get_ref().inner().get_ref().limit() == 0
        {
            return Err(Error::InputLimit { limit });
        }
        if reader.get_ref().exceeded() {
            return Err(Error::EventLimit {
                limit: config.max_event_bytes,
            });
        }
        let event = event.map_err(|error| match error {
            quick_xml::Error::Io(error) => Error::Io(error),
            error => Error::Xml(error),
        })?;
        let remaining_depth = config.max_depth.saturating_sub(frames.len());
        if let Some(Frame::XmlLiteral(literal)) = frames.last_mut() {
            if literal.fragment.consume(
                event,
                reader.resolver(),
                config.max_literal_bytes,
                remaining_depth,
                config.max_depth,
            )? {
                let Some(Frame::XmlLiteral(literal)) = frames.pop() else {
                    unreachable!("XML literal frame is active");
                };
                if !literal.emit {
                    buffer.clear();
                    continue;
                }
                let lexical = literal
                    .fragment
                    .finish(config.xml_literals, config.max_literal_bytes)?;
                let object = Literal::typed(lexical, iri(format!("{RDF}XMLLiteral"))?)
                    .map_err(|_| Error::Syntax("invalid XML literal datatype"))?;
                emit_statement(
                    Triple::new(literal.subject, literal.predicate, Term::Literal(object)),
                    literal.identity,
                    &mut sink,
                )
                .await?;
            }
            buffer.clear();
            continue;
        }
        match event {
            Event::Start(element) => {
                if frames.len() == config.max_depth {
                    return Err(Error::DepthLimit {
                        limit: config.max_depth,
                    });
                }
                let resolver = reader.resolver();
                let (namespace, local) = resolver.resolve_element(element.name());
                let (namespace, local) = expanded(namespace, local.as_ref())?;
                let namespace = namespace.as_ref();
                let attrs = attributes(resolver, &element, config.syntax)?;
                if frames.is_empty() && root_found {
                    return Err(Error::Syntax("expected exactly one document element"));
                }
                if !matches!(frames.last(), Some(Frame::Node { .. }))
                    && (attrs.annotation.is_some() || attrs.annotation_node_id.is_some())
                {
                    return Err(Error::Syntax(
                        "RDF annotation attributes require a property",
                    ));
                }
                match frames.last_mut() {
                    None if namespace == RDF && local == "RDF" => {
                        if attrs.about.is_some()
                            || attrs.id.is_some()
                            || attrs.node_id.is_some()
                            || attrs.resource.is_some()
                            || attrs.datatype.is_some()
                            || attrs.parse_type.is_some()
                            || !attrs.properties.is_empty()
                        {
                            return Err(Error::Unsupported("RDF root attributes"));
                        }
                        let context = apply_context(
                            Context {
                                base: fragment_free(&config.base)?,
                                language: None,
                                rdf12: false,
                                triple_terms: false,
                                direction: None,
                            },
                            &attrs,
                        )?;
                        frames.push(Frame::Root(context));
                        root_found = true;
                    }
                    None
                    | Some(
                        Frame::Root(_)
                        | Frame::Property(_)
                        | Frame::Collection(_)
                        | Frame::TripleTerm(_),
                    ) => {
                        let inherited = match frames.last_mut() {
                            Some(Frame::Root(context)) => context.clone(),
                            Some(Frame::Collection(collection)) => collection.context.clone(),
                            Some(Frame::TripleTerm(term)) => term.context.clone(),
                            Some(Frame::Property(property)) => {
                                if property.object.is_some() || property.datatype.is_some() {
                                    return Err(Error::Syntax(
                                        "multiple objects or datatype on nested property",
                                    ));
                                }
                                if !xml_whitespace(&property.text) {
                                    return Err(Error::Syntax("text around nested resource"));
                                }
                                property.text.clear();
                                property.context.clone()
                            }
                            _ => Context {
                                base: fragment_free(&config.base)?,
                                language: None,
                                rdf12: false,
                                triple_terms: false,
                                direction: None,
                            },
                        };
                        let context = apply_context(inherited, &attrs)?;
                        if attrs.resource.is_some()
                            || attrs.datatype.is_some()
                            || attrs.parse_type.is_some()
                        {
                            return Err(Error::Unsupported("node property attributes"));
                        }
                        let subject = if let Some(id) = attrs.id.as_deref() {
                            if attrs.about.is_some() || attrs.node_id.is_some() {
                                return Err(Error::Syntax("conflicting node identifiers"));
                            }
                            let identity =
                                register_id(id, &context.base, &mut ids, &mut id_bytes, limit)?;
                            Subject::Iri(identity)
                        } else {
                            match (attrs.about.as_deref(), attrs.node_id.as_deref()) {
                                (Some(about), None) => Subject::Iri(resolve(about, &context.base)?),
                                (None, Some(id)) => Subject::BlankNode(blank(config, id)?),
                                (None, None) => {
                                    Subject::BlankNode(fresh_blank(config, &mut anonymous_nodes)?)
                                }
                                (Some(_), Some(_)) => {
                                    return Err(Error::Syntax("conflicting node identifiers"));
                                }
                            }
                        };
                        if (namespace, local) != (RDF, "Description") {
                            if namespace == RDF
                                && (matches!(
                                    local,
                                    "RDF"
                                        | "ID"
                                        | "about"
                                        | "parseType"
                                        | "resource"
                                        | "nodeID"
                                        | "datatype"
                                        | "li"
                                        | "aboutEach"
                                        | "aboutEachPrefix"
                                        | "bagID"
                                ) || (config.syntax == Syntax::Rdf12 && local == "version"))
                            {
                                return Err(Error::Syntax("reserved RDF node name"));
                            }
                            let triple = Triple::new(
                                subject.clone(),
                                iri(RDF_TYPE.to_owned())?,
                                Term::Iri(iri(format!("{namespace}{local}"))?),
                            );
                            sink.emit(triple).await?;
                        }
                        emit_attributes(
                            attrs.properties,
                            &subject,
                            &context,
                            config.max_literal_bytes,
                            &mut sink,
                        )
                        .await?;
                        match frames.last_mut() {
                            Some(Frame::Property(property)) => {
                                property.nested_node = true;
                                property.object = Some(subject_term(&subject));
                            }
                            Some(Frame::Collection(collection)) => {
                                // Only the latest cell survives between items.
                                let cell = fresh_blank(config, &mut anonymous_nodes)?;
                                let link = collection.link(Term::BlankNode(cell.clone()))?;
                                emit_statement(
                                    link,
                                    std::mem::take(&mut collection.identity),
                                    &mut sink,
                                )
                                .await?;
                                sink.emit(Triple::new(
                                    Subject::BlankNode(cell.clone()),
                                    iri(RDF_FIRST.to_owned())?,
                                    subject_term(&subject),
                                ))
                                .await?;
                                collection.tail = Some(cell);
                            }
                            _ => {}
                        }
                        frames.push(Frame::Node {
                            context,
                            subject,
                            members: 0,
                        });
                        root_found = true;
                    }
                    Some(Frame::XmlLiteral(_)) => {
                        unreachable!("XML literal events are handled separately")
                    }
                    Some(Frame::Node {
                        context,
                        subject,
                        members,
                    }) => {
                        if attrs.about.is_some() {
                            return Err(Error::Syntax("property rdf:about"));
                        }
                        if namespace == RDF
                            && matches!(
                                local,
                                "RDF"
                                    | "Description"
                                    | "ID"
                                    | "about"
                                    | "parseType"
                                    | "resource"
                                    | "nodeID"
                                    | "datatype"
                                    | "aboutEach"
                                    | "aboutEachPrefix"
                                    | "bagID"
                            )
                        {
                            return Err(Error::Syntax("reserved RDF property name"));
                        }
                        let context = apply_context(context.clone(), &attrs)?;
                        let reification = attrs
                            .id
                            .as_deref()
                            .map(|id| {
                                register_id(id, &context.base, &mut ids, &mut id_bytes, limit)
                            })
                            .transpose()?;
                        let annotation = match (
                            attrs.annotation.as_deref(),
                            attrs.annotation_node_id.as_deref(),
                        ) {
                            (Some(reference), None) => {
                                Some(Subject::Iri(resolve(reference, &context.base)?))
                            }
                            (None, Some(label)) => Some(Subject::BlankNode(blank(config, label)?)),
                            (None, None) => None,
                            (Some(_), Some(_)) => {
                                return Err(Error::Syntax(
                                    "conflicting RDF annotation identifiers",
                                ));
                            }
                        };
                        let identity = StatementIdentity {
                            reification,
                            annotation,
                        };
                        let predicate = if (namespace, local) == (RDF, "li") {
                            // Every list item consumes document bytes. The input
                            // budget bounds the number of increments by usize::MAX.
                            *members += 1;
                            iri(format!("{RDF}_{members}"))?
                        } else {
                            iri(format!("{namespace}{local}"))?
                        };
                        if let Some(parse_type) = attrs.parse_type.as_deref() {
                            if attrs.resource.is_some()
                                || attrs.node_id.is_some()
                                || attrs.datatype.is_some()
                                || !attrs.properties.is_empty()
                            {
                                return Err(Error::Syntax(match parse_type {
                                    "Resource" => "conflicting attributes on parseType Resource",
                                    "Collection" => {
                                        "conflicting attributes on parseType Collection"
                                    }
                                    _ => "conflicting attributes on parseType property",
                                }));
                            }
                            if parse_type == "Triple" && context.triple_terms {
                                if identity.reification.is_some() || identity.annotation.is_some() {
                                    return Err(Error::Syntax(
                                        "statement identity on a triple term property",
                                    ));
                                }
                                sink.captures.push(None);
                                let subject = subject.clone();
                                frames.push(Frame::TripleTerm(Box::new(TripleTerm {
                                    subject,
                                    predicate,
                                    context,
                                })));
                            } else if !matches!(parse_type, "Resource" | "Collection") {
                                // The parseTypeOther production shares XML literal semantics.
                                // Triple is reserved only in the RDF 1.2 grammar.
                                let subject = subject.clone();
                                frames.push(Frame::XmlLiteral(Box::new(XmlLiteral {
                                    emit: config.syntax == Syntax::Rdf11 || parse_type != "Triple",
                                    subject,
                                    predicate,
                                    identity,
                                    fragment: xml_literal::Fragment::default(),
                                })));
                            } else if parse_type == "Collection" {
                                let subject = subject.clone();
                                frames.push(Frame::Collection(Box::new(Collection {
                                    identity,
                                    subject,
                                    predicate,
                                    context,
                                    tail: None,
                                })));
                            } else {
                                let resource = fresh_blank(config, &mut anonymous_nodes)?;
                                emit_statement(
                                    Triple::new(
                                        subject.clone(),
                                        predicate,
                                        Term::BlankNode(resource.clone()),
                                    ),
                                    identity,
                                    &mut sink,
                                )
                                .await?;
                                frames.push(Frame::Node {
                                    context,
                                    subject: Subject::BlankNode(resource),
                                    members: 0,
                                });
                            }
                        } else {
                            let object = match (attrs.resource.as_deref(), attrs.node_id.as_deref())
                            {
                                (Some(reference), None) => {
                                    Some(Term::Iri(resolve(reference, &context.base)?))
                                }
                                (None, Some(id)) => Some(Term::BlankNode(blank(config, id)?)),
                                (None, None) if !attrs.properties.is_empty() => Some(
                                    Term::BlankNode(fresh_blank(config, &mut anonymous_nodes)?),
                                ),
                                (None, None) => None,
                                (Some(_), Some(_)) => {
                                    return Err(Error::Syntax("conflicting property objects"));
                                }
                            };
                            let datatype = attrs
                                .datatype
                                .as_deref()
                                .map(|value| resolve(value, &context.base))
                                .transpose()?;
                            if !attrs.properties.is_empty() && datatype.is_some() {
                                return Err(Error::Unsupported(
                                    "datatype with property attributes",
                                ));
                            }
                            if object.is_some() && datatype.is_some() {
                                return Err(Error::Syntax("literal datatype on resource property"));
                            }
                            let subject = subject.clone();
                            frames.push(Frame::Property(Box::new(Property {
                                identity,
                                subject,
                                predicate,
                                context,
                                datatype,
                                object,
                                text: String::new(),
                                nested_node: false,
                                attributes: attrs.properties,
                            })));
                        }
                    }
                }
            }
            Event::End(_) => match frames.pop() {
                Some(Frame::TripleTerm(term)) => {
                    let captured = sink
                        .captures
                        .pop()
                        .expect("active triple-term capture")
                        .ok_or(Error::Syntax("triple term content emits no triples"))?;
                    sink.emit(Triple::new(
                        term.subject,
                        term.predicate,
                        Term::Triple(Box::new(captured)),
                    ))
                    .await?;
                }
                Some(Frame::Collection(collection)) => {
                    let link = collection.link(Term::Iri(iri(RDF_NIL.to_owned())?))?;
                    emit_statement(link, collection.identity, &mut sink).await?;
                }
                Some(Frame::Property(p)) => {
                    let object = match (p.object, p.datatype) {
                        (Some(object), _) if p.text.is_empty() => object,
                        (Some(_), _) => return Err(Error::Syntax("text in resource property")),
                        (None, Some(datatype)) => Term::Literal(
                            Literal::typed(p.text, datatype)
                                .map_err(|_| Error::Syntax("invalid typed literal"))?,
                        ),
                        (None, None) => Term::Literal(p.context.string(p.text)),
                    };
                    if !p.attributes.is_empty() {
                        let subject = match &object {
                            Term::Iri(iri) => Subject::Iri(iri.clone()),
                            Term::BlankNode(blank) => Subject::BlankNode(blank.clone()),
                            _ => {
                                return Err(Error::Syntax(
                                    "property attributes require a resource",
                                ));
                            }
                        };
                        emit_attributes(
                            p.attributes,
                            &subject,
                            &p.context,
                            config.max_literal_bytes,
                            &mut sink,
                        )
                        .await?;
                    }
                    emit_statement(
                        Triple::new(p.subject, p.predicate, object),
                        p.identity,
                        &mut sink,
                    )
                    .await?;
                }
                _ => {}
            },
            Event::Text(value) => {
                check_text(value.as_ref())?;
                append(
                    &mut frames,
                    &value.xml10_content(),
                    config.max_literal_bytes,
                )?;
            }
            Event::CData(value) => {
                check_text(value.as_ref())?;
                if !matches!(frames.last(), Some(Frame::Property(_))) {
                    return Err(Error::Syntax("CDATA outside a property"));
                }
                append(
                    &mut frames,
                    &value.xml10_content(),
                    config.max_literal_bytes,
                )?;
            }
            Event::GeneralRef(value) => {
                if !matches!(frames.last(), Some(Frame::Property(_))) {
                    return Err(Error::Syntax("entity reference outside a property"));
                }
                let character = match value.resolve_char_ref()? {
                    Some(character) => character,
                    None => match value.as_ref() {
                        "lt" => '<',
                        "gt" => '>',
                        "amp" => '&',
                        "apos" => '\'',
                        "quot" => '"',
                        _ => return Err(Error::Unsupported("custom XML entity")),
                    },
                };
                append(
                    &mut frames,
                    character.encode_utf8(&mut [0; 4]),
                    config.max_literal_bytes,
                )?;
            }
            Event::Comment(value) => {
                check_text(value.as_ref())?;
            }
            Event::PI(value) => {
                check_text(value.as_ref())?;
            }
            Event::Decl(declaration) if !root_found && !declaration_seen => {
                if declaration.version()?.as_ref() != "1.0"
                    || declaration
                        .encoding()
                        .transpose()
                        .map_err(|_| Error::Syntax("invalid XML encoding declaration"))?
                        .is_some_and(|value| !value.eq_ignore_ascii_case("UTF-8"))
                {
                    return Err(Error::Unsupported("only UTF-8 XML 1.0"));
                }
                declaration_seen = true;
            }
            Event::DocType(_) => return Err(Error::Unsupported("DTD")),
            Event::Decl(_) | Event::Empty(_) => return Err(Error::Syntax("unexpected XML event")),
            Event::Eof if root_found && frames.is_empty() => return Ok(()),
            Event::Eof => return Err(Error::Syntax("missing or incomplete RDF root")),
        }
        buffer.clear();
    }
}

fn subject_term(subject: &Subject) -> Term {
    match subject {
        Subject::Iri(iri) => Term::Iri(iri.clone()),
        Subject::BlankNode(blank) => Term::BlankNode(blank.clone()),
        Subject::Extension(never) => match *never {},
    }
}

fn fresh_blank<E>(config: &Config, counter: &mut usize) -> Result<BlankNodeId, Error<E>> {
    // An explicit rdf:nodeID is an NCName and cannot begin with a digit.
    // Each generated identity consumes at least one byte of the document.
    *counter += 1;
    BlankNodeId::try_new(config.scope.clone(), format!("0{counter}"))
        .map_err(|_| Error::Syntax("invalid blank node label"))
}

struct StatementSink<F> {
    output: F,
    captures: Vec<Option<Triple>>,
}

impl<F> StatementSink<F> {
    async fn emit<E>(&mut self, triple: Triple) -> Result<(), Error<E>>
    where
        F: AsyncFnMut(Triple) -> Result<(), E>,
    {
        match self.captures.last_mut() {
            Some(slot @ None) => {
                *slot = Some(triple);
                Ok(())
            }
            Some(Some(previous)) if *previous == triple => Ok(()),
            Some(Some(_)) => Err(Error::Syntax(
                "triple term content emits more than one distinct triple",
            )),
            None => (self.output)(triple).await.map_err(Error::Sink),
        }
    }
}

async fn emit_attributes<F, E>(
    attributes: BTreeMap<String, String>,
    subject: &Subject,
    context: &Context,
    max_literal_bytes: usize,
    sink: &mut StatementSink<F>,
) -> Result<(), Error<E>>
where
    F: AsyncFnMut(Triple) -> Result<(), E>,
{
    for (predicate, value) in attributes {
        let object = if predicate == RDF_TYPE {
            Term::Iri(resolve(&value, &context.base)?)
        } else {
            if value.len() > max_literal_bytes {
                return Err(Error::LiteralLimit {
                    limit: max_literal_bytes,
                });
            }
            Term::Literal(context.string(value))
        };
        sink.emit(Triple::new(subject.clone(), iri(predicate)?, object))
            .await?;
    }
    Ok(())
}

fn attributes<E>(
    resolver: &NamespaceResolver,
    element: &BytesStart<'_>,
    syntax: Syntax,
) -> Result<Attributes, Error<E>> {
    let mut result = Attributes::default();
    for attr in element.attributes() {
        let attr = attr.map_err(|_| Error::Syntax("invalid attribute"))?;
        if let Some(prefix) = attr.key.as_namespace_binding() {
            validate_namespace(prefix, &attr.value)?;
            continue;
        }
        let name = QName(attr.key.as_ref());
        let (namespace, local) = resolver.resolve_attribute(name);
        let value = attr.normalized_value(XmlVersion::Explicit1_0)?;
        check_text(&value)?;
        let destination = match (namespace, local.as_ref()) {
            (ResolveResult::Bound(namespace), "base") if namespace.0 == XML => &mut result.base,
            (ResolveResult::Bound(namespace), "lang") if namespace.0 == XML => &mut result.language,
            (namespace, local) => {
                let prefix = name.prefix();
                let xml_name = prefix.as_ref().map_or(local, AsRef::as_ref);
                if !matches!(namespace, ResolveResult::Unknown(_))
                    && xml_name
                        .get(..3)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("xml"))
                {
                    continue;
                }
                let (namespace, local) = expanded(namespace, local)?;
                match (namespace.as_ref(), local) {
                    (RDF, "about") => &mut result.about,
                    (RDF, "nodeID") => &mut result.node_id,
                    (RDF, "ID") => &mut result.id,
                    (RDF, "resource") => &mut result.resource,
                    (RDF, "datatype") => &mut result.datatype,
                    (RDF, "parseType") => &mut result.parse_type,
                    (RDF, "annotation") if syntax == Syntax::Rdf12 => &mut result.annotation,
                    (RDF, "annotationNodeID") if syntax == Syntax::Rdf12 => {
                        &mut result.annotation_node_id
                    }
                    (RDF, "version") if syntax == Syntax::Rdf12 => &mut result.rdf_version,
                    (ITS, "dir") if syntax == Syntax::Rdf12 => &mut result.direction,
                    (ITS, "version") if syntax == Syntax::Rdf12 => &mut result.its_version,
                    (
                        RDF,
                        "RDF" | "Description" | "li" | "aboutEach" | "aboutEachPrefix" | "bagID",
                    ) => {
                        return Err(Error::Syntax("reserved RDF attribute"));
                    }
                    (namespace, local) => {
                        let predicate = format!("{namespace}{local}");
                        if result
                            .properties
                            .insert(predicate, value.into_owned())
                            .is_some()
                        {
                            return Err(Error::Syntax("duplicate expanded attribute name"));
                        }
                        continue;
                    }
                }
            }
        };
        if destination.replace(value.into_owned()).is_some() {
            return Err(Error::Syntax("duplicate expanded attribute name"));
        }
    }
    Ok(result)
}

fn expanded<'a, E>(
    namespace: ResolveResult<'a>,
    local: &'a str,
) -> Result<(Cow<'a, str>, &'a str), Error<E>> {
    let ResolveResult::Bound(namespace) = namespace else {
        return Err(Error::Syntax("expected a namespace-qualified name"));
    };
    let namespace = normalize_namespace(namespace.0)?;
    let local = check_text(local)?;
    if !ncname(local) {
        return Err(Error::Syntax("invalid XML local name"));
    }
    Ok((namespace, local))
}

fn normalize_namespace<E>(raw: &str) -> Result<Cow<'_, str>, Error<E>> {
    let namespace = Attribute {
        key: QName("xmlns"),
        value: Cow::Borrowed(raw),
    }
    .normalized_value(XmlVersion::Explicit1_0)?;
    check_text(&namespace)?;
    IriRef::parse(&namespace).map_err(|_| Error::Syntax("invalid namespace IRI reference"))?;
    Ok(namespace)
}

fn validate_namespace<E>(prefix: PrefixDeclaration<'_>, raw: &str) -> Result<(), Error<E>> {
    let namespace = normalize_namespace(raw)?;
    let is_xml = prefix == PrefixDeclaration::Named("xml");
    if is_xml != (namespace == XML)
        || prefix == PrefixDeclaration::Named("xmlns")
        || namespace == "http://www.w3.org/2000/xmlns/"
    {
        return Err(Error::Syntax(
            "invalid namespace binding of a reserved XML name",
        ));
    }
    Ok(())
}

// XML 1.0 Fifth Edition NameStartChar and NameChar, excluding colon.
fn ncname_start(c: char) -> bool {
    matches!(c, 'A'..='Z' | '_' | 'a'..='z' | '\u{c0}'..='\u{d6}'
        | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}'
        | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}'
        | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}'
        | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

fn ncname_char(c: char) -> bool {
    ncname_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}'
            | '\u{203f}'..='\u{2040}')
}

fn ncname(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(ncname_start) && chars.all(ncname_char)
}

fn blank<E>(config: &Config, id: &str) -> Result<BlankNodeId, Error<E>> {
    if !ncname(id) {
        return Err(Error::Syntax("invalid rdf:nodeID"));
    }
    BlankNodeId::try_new(config.scope.clone(), id.to_owned())
        .map_err(|_| Error::Syntax("invalid blank node label"))
}

impl Context {
    fn string(&self, value: String) -> Literal {
        match (&self.language, self.direction.filter(|_| self.rdf12)) {
            (Some(language), Some(direction)) => {
                Literal::directional(value, language.clone(), direction)
            }
            (Some(language), None) => Literal::language_tagged(value, language.clone()),
            (None, _) => Literal::string(value),
        }
    }
}

fn apply_context<E>(mut context: Context, attributes: &Attributes) -> Result<Context, Error<E>> {
    if let Some(version) = attributes.rdf_version.as_deref() {
        context.triple_terms = version == "1.2";
        context.rdf12 = match version {
            "1.0" | "1.1" => false,
            "1.2" | "1.2-basic" => true,
            _ => return Err(Error::Unsupported("RDF version")),
        };
    }
    if let Some(version) = attributes.its_version.as_deref()
        && version != "2.0"
        && context.rdf12
    {
        return Err(Error::Unsupported("ITS version"));
    }
    if let Some(direction) = attributes.direction.as_deref()
        && context.rdf12
    {
        context.direction = match direction {
            "ltr" => Some(BaseDirection::Ltr),
            "rtl" => Some(BaseDirection::Rtl),
            "" => None,
            _ => return Err(Error::Syntax("invalid ITS direction")),
        };
    }

    if let Some(base) = &attributes.base {
        let resolved = resolve(base, &context.base)?;
        context.base = fragment_free(&resolved)?;
    }
    if let Some(language) = &attributes.language {
        context.language = if language.is_empty() {
            None
        } else {
            Some(
                LanguageTag::try_new(language.clone())
                    .map_err(|_| Error::Syntax("invalid language tag"))?,
            )
        };
    }
    Ok(context)
}

fn iri<E>(text: String) -> Result<Iri<String>, Error<E>> {
    Iri::parse_owned(text).map_err(|_| Error::Syntax("invalid expanded IRI"))
}

fn register_id<E>(
    id: &str,
    base: &Iri<String>,
    ids: &mut BTreeSet<Iri<String>>,
    id_bytes: &mut usize,
    limit: usize,
) -> Result<Iri<String>, Error<E>> {
    if !ncname(id) {
        return Err(Error::Syntax("invalid rdf:ID"));
    }
    let identity = resolve(&format!("#{id}"), base)?;
    if ids.contains(&identity) {
        return Err(Error::Syntax("duplicate resolved rdf:ID"));
    }
    let length = identity.as_str().len();
    if length > limit - *id_bytes {
        return Err(Error::IdLimit { limit });
    }
    *id_bytes += length;
    ids.insert(identity.clone());
    Ok(identity)
}

async fn emit_statement<F, E>(
    triple: Triple,
    statement_identity: StatementIdentity,
    sink: &mut StatementSink<F>,
) -> Result<(), Error<E>>
where
    F: AsyncFnMut(Triple) -> Result<(), E>,
{
    if let Some(identity) = statement_identity.reification {
        let identity = Subject::Iri(identity);
        for (predicate, object) in [
            ("subject", subject_term(triple.subject())),
            ("predicate", Term::Iri(triple.predicate().clone())),
            ("object", triple.object().clone()),
            ("type", Term::Iri(iri(format!("{RDF}Statement"))?)),
        ] {
            sink.emit(Triple::new(
                identity.clone(),
                iri(format!("{RDF}{predicate}"))?,
                object,
            ))
            .await?;
        }
    }
    if let Some(annotation) = statement_identity.annotation {
        sink.emit(Triple::new(
            annotation,
            iri(format!("{RDF}reifies"))?,
            Term::Triple(Box::new(triple.clone())),
        ))
        .await?;
    }
    sink.emit(triple).await
}

fn fragment_free<E>(base: &Iri<String>) -> Result<Iri<String>, Error<E>> {
    match base.as_str().split_once('#') {
        Some((fragment_free, _)) => iri(fragment_free.to_owned()),
        None => Ok(base.clone()),
    }
}

fn resolve<E>(text: &str, base: &Iri<String>) -> Result<Iri<String>, Error<E>> {
    IriRef::parse(text)
        .map_err(|_| Error::Syntax("invalid IRI reference"))?
        .resolve_against(base)
        .map_err(|_| Error::Syntax("IRI reference could not be resolved"))
}

fn append<E>(frames: &mut [Frame], text: &str, limit: usize) -> Result<(), Error<E>> {
    check_text(text)?;
    match frames.last_mut() {
        Some(Frame::Property(p)) if p.nested_node => {
            if xml_whitespace(text) {
                Ok(())
            } else {
                Err(Error::Syntax("text around nested resource"))
            }
        }
        Some(Frame::Property(p)) => {
            if text.len() > limit - p.text.len() {
                return Err(Error::LiteralLimit { limit });
            }
            p.text.push_str(text);
            Ok(())
        }
        _ if xml_whitespace(text) => Ok(()),
        _ => Err(Error::Syntax("unexpected text outside a property")),
    }
}

fn xml_whitespace(text: &str) -> bool {
    text.bytes()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

fn check_text<E>(text: &str) -> Result<&str, Error<E>> {
    if text.chars().any(|c| !matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')) {
        return Err(Error::Syntax("invalid XML 1.0 character"));
    }
    Ok(text)
}

mod writer;
pub use writer::{WriteError, Writer};
