//! Inherited XML base, language, direction, and RDF version state.

use std::sync::Arc;

use iri_rfc3987::Iri;
use rdf_structural_model::{BaseDirection, LanguageTag, Literal, LiteralFacets, LiteralMetadata};

use crate::attributes::Attributes;
use crate::terms::{fragment_free, resolve};
use crate::vocabulary::Vocabulary;
use crate::{Config, Error};

/// The inherited state of one element, shared by every element that does
/// not change it: cloning a context never copies its base or language.
#[derive(Clone)]
pub(crate) struct Context(Arc<State>);

#[derive(Clone)]
struct State {
    base: Arc<Iri<String>>,
    language: Option<LanguageTag>,
    rdf12: bool,
    triple_terms: bool,
    direction: Option<BaseDirection>,
}

impl Context {
    /// The context outside every element: the configured base only.
    pub(crate) fn document(config: &Config) -> Result<Self, Error> {
        Ok(Self(Arc::new(State {
            base: Arc::new(fragment_free(&config.base)?),
            language: None,
            rdf12: false,
            triple_terms: false,
            direction: None,
        })))
    }

    pub(crate) fn base(&self) -> &Iri<String> {
        &self.0.base
    }

    /// The base IRI as shared by every context that inherits it.
    pub(crate) fn shared_base(&self) -> &Arc<Iri<String>> {
        &self.0.base
    }

    pub(crate) fn triple_terms(&self) -> bool {
        self.0.triple_terms
    }

    /// A plain literal in this context's language and direction.
    pub(crate) fn string(&self, value: String, rdf: &Vocabulary) -> Result<Literal, Error> {
        let state = &*self.0;
        let metadata = match (&state.language, state.direction.filter(|_| state.rdf12)) {
            (Some(language), Some(direction)) => LiteralMetadata::new(
                rdf.dir_lang_string(),
                LiteralFacets::Directional {
                    language: language.clone(),
                    direction,
                },
            ),
            (Some(language), None) => LiteralMetadata::new(
                rdf.lang_string.clone(),
                LiteralFacets::Language(language.clone()),
            ),
            (None, _) => LiteralMetadata::new(rdf.string.clone(), LiteralFacets::None),
        };
        Literal::try_new(value, metadata).map_err(|_| Error::Syntax("invalid literal facets"))
    }

    /// Whether both contexts are the same shared state.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Derive the context of an element from its inherited context.
    pub(crate) fn apply(self, attributes: &Attributes) -> Result<Self, Error> {
        if !attributes.changes_context() {
            return Ok(self);
        }
        let mut state = Arc::unwrap_or_clone(self.0);
        state.apply(attributes)?;
        Ok(Self(Arc::new(state)))
    }
}

impl State {
    fn apply(&mut self, attributes: &Attributes) -> Result<(), Error> {
        if let Some(version) = attributes.rdf_version.as_deref() {
            self.triple_terms = version == "1.2";
            self.rdf12 = match version {
                "1.0" | "1.1" => false,
                "1.2" | "1.2-basic" => true,
                _ => return Err(Error::Unsupported("RDF version")),
            };
        }
        if let Some(version) = attributes.its_version.as_deref()
            && version != "2.0"
            && self.rdf12
        {
            return Err(Error::Unsupported("ITS version"));
        }
        if let Some(direction) = attributes.direction.as_deref()
            && self.rdf12
        {
            self.direction = match direction {
                "ltr" => Some(BaseDirection::Ltr),
                "rtl" => Some(BaseDirection::Rtl),
                "" => None,
                _ => return Err(Error::Syntax("invalid ITS direction")),
            };
        }

        if let Some(base) = &attributes.base {
            let resolved = resolve(base, &self.base)?;
            self.base = Arc::new(fragment_free(&resolved)?);
        }
        if let Some(language) = &attributes.language {
            self.language = if language.is_empty() {
                None
            } else {
                Some(
                    LanguageTag::try_new(language.to_string())
                        .map_err(|_| Error::Syntax("invalid language tag"))?,
                )
            };
        }
        Ok(())
    }
}
