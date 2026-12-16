//! Start-element handling: the document element and node elements.

use quick_xml::events::BytesStart;
use quick_xml::name::NamespaceResolver;
use rdf_structural_model::{Subject, Term, Triple};

use super::Document;
use crate::attributes::{Attributes, expanded, reserved_rdf_name};
use crate::context::Context;
use crate::frame::Frame;
use crate::terms::{blank, fresh_blank, iri, resolve, subject_term, xml_whitespace};
use crate::{Error, RDF, RDF_FIRST, RDF_TYPE};

mod property;

/// The expanded name of a start element and its classified attributes.
pub(super) struct Element {
    name: String,
    attributes: Attributes,
}

impl Element {
    fn rdf_name(&self) -> Option<&str> {
        self.name.strip_prefix(RDF)
    }
}

impl Document {
    pub(super) fn start(
        &mut self,
        element: &BytesStart<'_>,
        resolver: &NamespaceResolver,
    ) -> Result<(), Error> {
        if self.frames.len() == self.config.max_depth {
            return Err(Error::DepthLimit {
                limit: self.config.max_depth,
            });
        }
        // Parse the attributes first: this validates the element's namespace
        // declarations before `expanded` relies on them.
        let attributes = Attributes::parse(resolver, element, self.config.syntax)?;
        let (namespace, local) = resolver.resolve_element(element.name());
        let (namespace, local) = expanded(namespace, local.as_ref())?;
        let element = Element {
            name: format!("{namespace}{local}"),
            attributes,
        };
        if self.frames.is_empty() && self.root_found {
            return Err(Error::Syntax("expected exactly one document element"));
        }
        if !matches!(self.frames.last(), Some(Frame::Node { .. }))
            && (element.attributes.annotation.is_some()
                || element.attributes.annotation_node_id.is_some())
        {
            return Err(Error::Syntax(
                "RDF annotation attributes require a property",
            ));
        }
        match self.frames.last() {
            None if element.rdf_name() == Some("RDF") => self.start_root(&element.attributes),
            None
            | Some(
                Frame::Root(_) | Frame::Property(_) | Frame::Collection(_) | Frame::TripleTerm(_),
            ) => self.start_node(element),
            Some(Frame::XmlLiteral(_)) => {
                unreachable!("XML literal events are handled separately")
            }
            Some(Frame::Node { .. }) => self.start_property(element),
        }
    }

    fn start_root(&mut self, attrs: &Attributes) -> Result<(), Error> {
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
        let context = Context::document(&self.config)?.apply(attrs)?;
        self.frames.push(Frame::Root(context));
        self.root_found = true;
        Ok(())
    }

    fn inherited_context(&mut self) -> Result<Context, Error> {
        match self.frames.last_mut() {
            Some(Frame::Root(context)) => Ok(context.clone()),
            Some(Frame::Collection(collection)) => Ok(collection.context.clone()),
            Some(Frame::TripleTerm(term)) => Ok(term.context.clone()),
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
                Ok(property.context.clone())
            }
            _ => Context::document(&self.config),
        }
    }

    fn node_subject(&mut self, attrs: &Attributes, context: &Context) -> Result<Subject, Error> {
        if let Some(id) = attrs.id.as_deref() {
            if attrs.about.is_some() || attrs.node_id.is_some() {
                return Err(Error::Syntax("conflicting node identifiers"));
            }
            return Ok(Subject::Iri(self.ids.register(id, &context.base)?));
        }
        Ok(match (attrs.about.as_deref(), attrs.node_id.as_deref()) {
            (Some(about), None) => Subject::Iri(resolve(about, &context.base)?),
            (None, Some(id)) => Subject::BlankNode(blank(&self.config, id)?),
            (None, None) => {
                Subject::BlankNode(fresh_blank(&self.config, &mut self.anonymous_nodes)?)
            }
            (Some(_), Some(_)) => return Err(Error::Syntax("conflicting node identifiers")),
        })
    }

    fn start_node(&mut self, element: Element) -> Result<(), Error> {
        let inherited = self.inherited_context()?;
        let context = inherited.apply(&element.attributes)?;
        let attrs = &element.attributes;
        if attrs.resource.is_some() || attrs.datatype.is_some() || attrs.parse_type.is_some() {
            return Err(Error::Unsupported("node property attributes"));
        }
        let subject = self.node_subject(attrs, &context)?;
        let rdf_name = element.rdf_name();
        if rdf_name != Some("Description") {
            if rdf_name
                .is_some_and(|name| name == "li" || reserved_rdf_name(name, self.config.syntax))
            {
                return Err(Error::Syntax("reserved RDF node name"));
            }
            self.output.triple(Triple::new(
                subject.clone(),
                iri(RDF_TYPE.to_owned())?,
                Term::Iri(iri(element.name)?),
            ));
        }
        self.output.attributes(
            element.attributes.properties,
            subject.clone(),
            context.clone(),
            self.config.max_literal_bytes,
        );
        match self.frames.last_mut() {
            Some(Frame::Property(property)) => {
                property.nested_node = true;
                property.object = Some(subject_term(&subject));
            }
            Some(Frame::Collection(collection)) => {
                // Only the latest cell survives between items.
                let cell = fresh_blank(&self.config, &mut self.anonymous_nodes)?;
                let link = collection.link(Term::BlankNode(cell.clone()))?;
                self.output
                    .statement(link, std::mem::take(&mut collection.identity));
                self.output.triple(Triple::new(
                    Subject::BlankNode(cell.clone()),
                    iri(RDF_FIRST.to_owned())?,
                    subject_term(&subject),
                ));
                collection.tail = Some(cell);
            }
            _ => {}
        }
        self.frames.push(Frame::Node {
            context,
            subject,
            members: 0,
        });
        self.root_found = true;
        Ok(())
    }
}
