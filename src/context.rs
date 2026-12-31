//! Inherited XML base, language, direction, and RDF version state.

use std::sync::Arc;

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BaseDirection, LanguageTag, Literal, LiteralFacets, LiteralMetadata, RDF_DIR_LANG_STRING,
};

use crate::Error;
use crate::attributes::Attributes;
use crate::base::Base;
use crate::vocabulary::Vocabulary;

/// The inherited state of one element, shared by every element that does
/// not change it: cloning a context never copies its base or language.
#[derive(Clone)]
pub(crate) struct Context(Arc<State>);

#[derive(Clone)]
struct State {
    base: Base,
    language: Option<LanguageTag>,
    rdf12: bool,
    triple_terms: bool,
    direction: Option<BaseDirection>,
    /// Whether the element that made this context has an `its:dir`.
    states_direction: bool,
}

impl Context {
    /// The context outside every element: the document base only.
    pub(crate) fn document(base: Base) -> Self {
        Self(Arc::new(State {
            base,
            language: None,
            rdf12: false,
            triple_terms: false,
            direction: None,
            states_direction: false,
        }))
    }

    pub(crate) fn base(&self) -> &Base {
        &self.0.base
    }

    pub(crate) fn triple_terms(&self) -> bool {
        self.0.triple_terms
    }

    /// Whether the version of RDF in force has base directions.
    pub(crate) fn has_directions(&self) -> bool {
        self.0.rdf12
    }

    /// The base direction of the text in this context.
    pub(crate) fn direction(&self) -> Option<&'static str> {
        let direction = self.0.direction.filter(|_| self.0.rdf12)?;
        Some(match direction {
            BaseDirection::Ltr => "ltr",
            BaseDirection::Rtl => "rtl",
        })
    }

    /// The base direction of the element that made this context, if its text
    /// loses it because it has no language.
    pub(crate) fn direction_without_language(&self) -> Option<&'static str> {
        self.direction()
            .filter(|_| self.0.language.is_none() && self.0.states_direction)
    }

    /// A plain literal in this context's language and direction.
    #[inline]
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
                rdf.lang_string().clone(),
                LiteralFacets::Language(language.clone()),
            ),
            (None, _) => LiteralMetadata::new(rdf.string().clone(), LiteralFacets::None),
        };
        Literal::try_new(value, metadata).map_err(|_| Error::Syntax("invalid literal facets"))
    }

    /// As [`Self::string`], in the text of the caller and this context.
    pub(crate) fn lent_string<'a>(
        &'a self,
        value: &'a str,
        rdf: &'a Vocabulary,
    ) -> Literal<&'a str> {
        let state = &*self.0;
        let metadata = match (&state.language, state.direction.filter(|_| state.rdf12)) {
            (Some(language), Some(direction)) => LiteralMetadata::new(
                Iri::parse(RDF_DIR_LANG_STRING).expect("a vocabulary IRI"),
                LiteralFacets::Directional {
                    language: language.as_ref(),
                    direction,
                },
            ),
            (Some(language), None) => LiteralMetadata::new(
                rdf.lang_string().borrow(),
                LiteralFacets::Language(language.as_ref()),
            ),
            (None, _) => LiteralMetadata::new(rdf.string().borrow(), LiteralFacets::None),
        };
        Literal::try_new(value, metadata).expect("facets that match their datatype")
    }

    /// The bytes that this context takes in an element with `outer` around it.
    pub(crate) fn added_to(&self, outer: &Self) -> usize {
        if self.is_same(outer) {
            return 0;
        }
        let language = self.0.language.as_ref().map_or(0, |tag| tag.as_str().len());
        self.0.base.added_to(&outer.0.base) + language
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

        self.states_direction = attributes.direction.is_some();

        if let Some(base) = &attributes.base {
            self.base = self.base.inner(base)?;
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
