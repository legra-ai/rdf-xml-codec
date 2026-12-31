//! Start-element handling: the document element and node elements.

use quick_xml::events::BytesStart;
use rdf_structural_model::{Subject, Term, Triple};

use super::Document;
use crate::Error;
use crate::attributes::{Attributes, reserved_rdf_name};
use crate::context::Context;
use crate::emission::Ready;
use crate::frame::{Frame, Node, PropertyValue};
use crate::held::OwnText;
use crate::terms::{blank, fresh_blank, subject_term, xml_whitespace};
use crate::xml_name::ExpandedName;

mod property;

/// The expanded name of a start element and its classified attributes,
/// which stay in the start handler's frame instead of moving with the name.
pub(super) struct Element<'a, 'e> {
    name: ExpandedName,
    attributes: &'a mut Attributes<'e>,
}

impl Element<'_, '_> {
    fn rdf_name(&self) -> Option<&str> {
        self.name.rdf_local()
    }
}

impl Document {
    pub(super) fn start(&mut self, element: &BytesStart<'_>) -> Result<(), Error> {
        if self.frames.len() == self.config.max_depth {
            return Err(Error::DepthLimit {
                limit: self.config.max_depth,
            });
        }
        let name = self.scopes.element_name(element.name())?;
        let mut attributes = Attributes::default();
        attributes.read(
            &mut self.scopes,
            element,
            self.config.syntax,
            &self.entities,
            &mut self.losses,
        )?;
        let element = Element {
            name,
            attributes: &mut attributes,
        };
        if self.frames.is_empty() && self.root_found {
            return Err(Error::Syntax("expected exactly one document element"));
        }
        if !matches!(self.frames.last(), Some(Frame::Node(_)))
            && (element.attributes.annotation.is_some()
                || element.attributes.annotation_node_id.is_some())
        {
            return Err(Error::Syntax(
                "RDF annotation attributes require a property",
            ));
        }
        match self.frames.last() {
            None if element.rdf_name() == Some("RDF") => self.start_root(element.attributes),
            None
            | Some(
                Frame::Root(_) | Frame::Property | Frame::Collection(_) | Frame::TripleTerm(_),
            ) => self.start_node(element),
            Some(Frame::XmlLiteral(_)) => {
                unreachable!("XML literal events are handled separately")
            }
            Some(Frame::Node(_)) => self.start_property(element),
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
        let outer = Context::document(self.scopes.base());
        let context = outer.clone().apply(attrs)?;
        self.scopes.held.hold(context.added_to(&outer))?;
        self.losses.note_context(&outer, &context, attrs);
        self.push_frame(Frame::Root(context));
        self.saw_root();
        self.root_found = true;
        Ok(())
    }

    fn inherited_context(&mut self) -> Result<Context, Error> {
        match self.frames.last_mut() {
            Some(Frame::Root(context)) => Ok(context.clone()),
            Some(Frame::Collection(collection)) => Ok(collection.context.clone()),
            Some(Frame::TripleTerm(term)) => Ok(term.context.clone()),
            Some(Frame::Property) => {
                let property = self.properties.innermost();
                if !matches!(property.value, PropertyValue::Text) {
                    return Err(Error::Syntax(
                        "multiple objects or datatype on nested property",
                    ));
                }
                if !xml_whitespace(&property.text) {
                    return Err(Error::Syntax("text around nested resource"));
                }
                property.drop_space();
                match &property.context {
                    Some(context) => Ok(context.clone()),
                    None => Ok(Self::property_node(&self.frames).context.clone()),
                }
            }
            _ => Ok(Context::document(self.scopes.base())),
        }
    }

    fn node_subject(&mut self, attrs: &Attributes, context: &Context) -> Result<Subject, Error> {
        if let Some(id) = attrs.id.as_deref() {
            if attrs.about.is_some() || attrs.node_id.is_some() {
                return Err(Error::Syntax("conflicting node identifiers"));
            }
            return Ok(Subject::Iri(self.ids.register(id, context.base())?));
        }
        Ok(match (attrs.about.as_deref(), attrs.node_id.as_deref()) {
            (Some(about), None) => Subject::Iri(context.base().resolve(about)?),
            (None, Some(id)) => Subject::BlankNode(blank(&self.config, id)?),
            (None, None) => {
                Subject::BlankNode(fresh_blank(&self.config, &mut self.anonymous_nodes)?)
            }
            (Some(_), Some(_)) => return Err(Error::Syntax("conflicting node identifiers")),
        })
    }

    fn start_node(&mut self, element: Element<'_, '_>) -> Result<(), Error> {
        let inherited = self.inherited_context()?;
        let attrs = &*element.attributes;
        let context = match self.languages.changed(&inherited, attrs)? {
            Some(context) => {
                self.losses.note_context(&inherited, &context, attrs);
                let texts = Attributes::texts_of(&attrs.properties);
                self.losses.note_texts(&context, texts);
                self.scopes.held.hold(context.added_to(&inherited))?;
                context
            }
            None => inherited,
        };
        if attrs.resource.is_some() || attrs.datatype.is_some() || attrs.parse_type.is_some() {
            return Err(Error::Unsupported("node property attributes"));
        }
        let subject = self.node_subject(attrs, &context)?;
        // A property element around the node holds the subject as its value.
        let copies = 1 + usize::from(matches!(self.frames.last(), Some(Frame::Property)));
        self.scopes.held.hold(subject.text_bytes() * copies)?;
        let rdf_name = element.rdf_name();
        let is_typed = rdf_name != Some("Description");
        let has_statements = is_typed || !element.attributes.properties.is_empty();
        if is_typed {
            if rdf_name
                .is_some_and(|name| name == "li" || reserved_rdf_name(name, self.config.syntax))
            {
                return Err(Error::Syntax("reserved RDF node name"));
            }
            let name = element.name.into_iri();
            match self.output.vacant_ready() {
                Some(slot) => *slot = Ready::Type(name),
                None => self.output.triple(
                    Triple::new(subject.clone(), self.rdf.type_().clone(), Term::Iri(name)),
                    None,
                ),
            }
        }
        if !element.attributes.properties.is_empty() {
            // They are gone before the next element starts.
            self.scopes.held.release(element.attributes.property_bytes);
            self.output.attributes(
                std::mem::take(&mut element.attributes.properties),
                subject.clone(),
                context.clone(),
                self.config.max_literal_bytes,
            );
        }
        match self.frames.last_mut() {
            Some(Frame::Property) => {
                let property = self.properties.innermost();
                property.nested_node = true;
                property.value = PropertyValue::Object(subject_term(&subject));
            }
            Some(Frame::Collection(collection)) => {
                // Only the latest cell survives between items.
                let cell = fresh_blank(&self.config, &mut self.anonymous_nodes)?;
                let link = collection.link(Term::BlankNode(cell.clone()), &self.rdf.rest());
                self.output
                    .statement(link, None, std::mem::take(&mut collection.identity));
                self.output.triple(
                    Triple::new(
                        Subject::BlankNode(cell.clone()),
                        self.rdf.first(),
                        subject_term(&subject),
                    ),
                    None,
                );
                collection.head.get_or_insert_with(|| cell.clone());
                collection.tail = Some(cell);
            }
            None | Some(Frame::Root(_)) => self.top_nodes += 1,
            _ => {}
        }
        self.saw_node(&subject, has_statements);
        self.push_frame(Node::frame(context, subject));
        self.root_found = true;
        Ok(())
    }
}
