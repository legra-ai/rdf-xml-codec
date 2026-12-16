//! Inherited XML base, language, direction, and RDF version state.

use iri_rfc3987::Iri;
use rdf_structural_model::{BaseDirection, LanguageTag, Literal};

use crate::attributes::Attributes;
use crate::terms::{fragment_free, resolve};
use crate::{Config, Error};

#[derive(Clone)]
pub(crate) struct Context {
    pub(crate) base: Iri<String>,
    language: Option<LanguageTag>,
    rdf12: bool,
    pub(crate) triple_terms: bool,
    direction: Option<BaseDirection>,
}

impl Context {
    /// The context outside every element: the configured base only.
    pub(crate) fn document(config: &Config) -> Result<Self, Error> {
        Ok(Self {
            base: fragment_free(&config.base)?,
            language: None,
            rdf12: false,
            triple_terms: false,
            direction: None,
        })
    }

    pub(crate) fn string(&self, value: String) -> Literal {
        match (&self.language, self.direction.filter(|_| self.rdf12)) {
            (Some(language), Some(direction)) => {
                Literal::directional(value, language.clone(), direction)
            }
            (Some(language), None) => Literal::language_tagged(value, language.clone()),
            (None, _) => Literal::string(value),
        }
    }

    /// Derive the context of an element from its inherited context.
    pub(crate) fn apply(mut self, attributes: &Attributes) -> Result<Self, Error> {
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
            self.base = fragment_free(&resolved)?;
        }
        if let Some(language) = &attributes.language {
            self.language = if language.is_empty() {
                None
            } else {
                Some(
                    LanguageTag::try_new(language.clone())
                        .map_err(|_| Error::Syntax("invalid language tag"))?,
                )
            };
        }
        Ok(self)
    }
}
