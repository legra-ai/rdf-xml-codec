//! Start-element handling for property elements.

use iri_rfc3987::Iri;
use rdf_structural_model::{Subject, Term, Triple};

use super::Element;
use crate::attributes::{Attributes, reserved_rdf_name};
use crate::context::Context;
use crate::document::Document;
use crate::frame::{
    Collection, Frame, Node, PropertyValue, StatementIdentity, TripleTerm, XmlLiteral,
};
use crate::held::OwnText;
use crate::terms::{blank, fresh_blank, iri};
use crate::{Error, LossKind, RDF, Syntax, xml_literal};

/// A property element's predicate, context, and statement identity. Its
/// subject is the enclosing node's.
struct Head {
    predicate: Iri<String>,
    /// The element's own context, or `None` when it inherits the enclosing
    /// node's context unchanged.
    context: Option<Context>,
    identity: StatementIdentity,
}

impl Head {
    /// The context of the property element, given the enclosing node's.
    fn context<'c>(&'c self, node: &'c Context) -> &'c Context {
        self.context.as_ref().unwrap_or(node)
    }
}

impl Document {
    pub(in crate::document) fn start_property(
        &mut self,
        element: Element<'_, '_>,
    ) -> Result<(), Error> {
        let rdf_name = element.rdf_name();
        let attrs = &*element.attributes;
        if attrs.about.is_some() {
            return Err(Error::Syntax("property rdf:about"));
        }
        if rdf_name.is_some_and(|name| {
            name == "Description" || reserved_rdf_name(name, self.config.syntax)
        }) {
            return Err(Error::Syntax("reserved RDF property name"));
        }
        let is_member = rdf_name == Some("li");
        let Some(Frame::Node(node)) = self.frames.last_mut() else {
            unreachable!("property elements start inside a node");
        };
        let Element { name, attributes } = element;
        let attrs = &*attributes;
        let context = self.languages.changed(&node.context, attrs)?;
        if let Some(context) = &context {
            self.losses.note_context(&node.context, context, attrs);
            self.scopes.held.hold(context.added_to(&node.context))?;
        }
        let predicate = if is_member {
            // Every list item consumes document bytes. The input
            // budget bounds the number of increments by usize::MAX.
            node.members += 1;
            iri(format!("{RDF}_{}", node.members))?
        } else {
            name.into_iri()
        };
        let identity = if attrs.states_identity() {
            let context = context
                .clone()
                .unwrap_or_else(|| Self::innermost_node(&self.frames).context.clone());
            self.statement_identity(attrs, &context)?
        } else {
            StatementIdentity::default()
        };
        self.scopes
            .held
            .hold(predicate.as_str().len() + identity.text_bytes())?;
        let head = Head {
            predicate,
            context,
            identity,
        };
        self.saw_property();
        match attrs.parse_type.as_deref() {
            Some(parse_type) => self.start_parse_type(parse_type, attrs, head),
            None => self.start_plain_property(attributes, head),
        }
    }

    /// The most bytes of the label of a node that the document gives no name.
    const GENERATED_LABEL: usize = 32;

    /// The innermost frame, the node element enclosing a property element
    /// that starts.
    fn innermost_node(frames: &[Frame]) -> &Node {
        match frames.last() {
            Some(Frame::Node(node)) => node,
            _ => unreachable!("property elements start inside a node"),
        }
    }

    fn statement_identity(
        &mut self,
        attrs: &Attributes,
        context: &Context,
    ) -> Result<StatementIdentity, Error> {
        let reification = attrs
            .id
            .as_deref()
            .map(|id| self.ids.register(id, context.base()))
            .transpose()?;
        let annotation = match (
            attrs.annotation.as_deref(),
            attrs.annotation_node_id.as_deref(),
        ) {
            (Some(reference), None) => Some(Subject::Iri(context.base().resolve(reference)?)),
            (None, Some(label)) => Some(Subject::BlankNode(blank(&self.config, label)?)),
            (None, None) => None,
            (Some(_), Some(_)) => {
                return Err(Error::Syntax("conflicting RDF annotation identifiers"));
            }
        };
        Ok(StatementIdentity::new(reification, annotation))
    }

    fn start_parse_type(
        &mut self,
        parse_type: &str,
        attrs: &Attributes,
        head: Head,
    ) -> Result<(), Error> {
        if attrs.resource.is_some()
            || attrs.node_id.is_some()
            || attrs.datatype.is_some()
            || !attrs.properties.is_empty()
        {
            return Err(Error::Syntax(match parse_type {
                "Resource" => "conflicting attributes on parseType Resource",
                "Collection" => "conflicting attributes on parseType Collection",
                _ => "conflicting attributes on parseType property",
            }));
        }
        let Head {
            predicate,
            context,
            identity,
        } = head;
        let context = context.unwrap_or_else(|| Self::innermost_node(&self.frames).context.clone());
        let subject = self.enclosing_subject();
        // The new frame has a subject of its own, and an item of a collection
        // two cells.
        let mut bytes = subject.text_bytes();
        if parse_type == "Collection" {
            bytes += 2 * (self.config.scope.as_str().len() + Self::GENERATED_LABEL);
        }
        self.scopes.held.hold(bytes)?;
        if parse_type == "Triple" && context.triple_terms() {
            if identity.is_some() {
                return Err(Error::Syntax(
                    "statement identity on a triple term property",
                ));
            }
            self.output.begin_capture(self.config.triple_nesting)?;
            self.saw_term();
            self.push_frame(Frame::TripleTerm(Box::new(TripleTerm {
                subject,
                predicate,
                context,
            })));
        } else if !matches!(parse_type, "Resource" | "Collection") {
            // The parseTypeOther production shares XML literal semantics.
            // Triple is reserved only in the RDF 1.2 grammar.
            let emit = self.config.syntax == Syntax::Rdf11 || parse_type != "Triple";
            if emit {
                self.losses.note_typed(&context, attrs);
            } else {
                self.losses.note(LossKind::TripleTerm, predicate.as_str());
            }
            self.push_frame(Frame::XmlLiteral(Box::new(XmlLiteral {
                emit,
                subject,
                predicate,
                identity,
                fragment: xml_literal::Fragment::new(self.config.xml_literals),
                start: None,
            })));
        } else if parse_type == "Collection" {
            self.push_frame(Frame::Collection(Box::new(Collection {
                identity,
                subject,
                predicate,
                context,
                head: None,
                tail: None,
            })));
        } else {
            let resource = fresh_blank(&self.config, &mut self.anonymous_nodes)?;
            let statement = Triple::new(subject, predicate, Term::BlankNode(resource.clone()));
            self.saw_resource(&statement);
            self.output.statement(statement, None, identity);
            self.push_frame(Node::frame(context, Subject::BlankNode(resource)));
        }
        Ok(())
    }

    #[inline(always)]
    fn start_plain_property(
        &mut self,
        attrs: &mut Attributes<'_>,
        head: Head,
    ) -> Result<(), Error> {
        let context = head.context(&Self::innermost_node(&self.frames).context);
        let object = match (attrs.resource.as_deref(), attrs.node_id.as_deref()) {
            (Some(reference), None) => Some(Term::Iri(context.base().resolve(reference)?)),
            (None, Some(id)) => Some(Term::BlankNode(blank(&self.config, id)?)),
            (None, None) if !attrs.properties.is_empty() => Some(Term::BlankNode(fresh_blank(
                &self.config,
                &mut self.anonymous_nodes,
            )?)),
            (None, None) => None,
            (Some(_), Some(_)) => return Err(Error::Syntax("conflicting property objects")),
        };
        let datatype = attrs
            .datatype
            .as_deref()
            .map(|value| self.datatypes.resolve(value, context.base()))
            .transpose()?;
        if !attrs.properties.is_empty() && datatype.is_some() {
            return Err(Error::Unsupported("datatype with property attributes"));
        }
        if object.is_some() && datatype.is_some() {
            return Err(Error::Syntax("literal datatype on resource property"));
        }
        let value = match (object, datatype) {
            (Some(object), _) => PropertyValue::Object(object),
            (None, Some(datatype)) => {
                if let Some(context) = &head.context {
                    self.losses.note_typed(context, attrs);
                }
                PropertyValue::Typed(datatype)
            }
            (None, None) => PropertyValue::Text,
        };
        self.scopes.held.hold(value.text_bytes())?;
        self.properties.open(
            head.identity,
            head.predicate,
            head.context,
            value,
            std::mem::take(&mut attrs.properties),
        );
        self.push_frame(Frame::Property);
        Ok(())
    }
}
