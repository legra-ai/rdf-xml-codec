//! Stands in for the sights of the parser where the feature that reads
//! comments is off.

use quick_xml::events::Event;
use rdf_structural_model::{Subject, Triple};

use super::Document;
use crate::frame::Collection;

#[expect(clippy::unused_self, reason = "the same calls as with the feature")]
impl Document {
    #[inline]
    pub(super) const fn is_unwatched(&self) -> bool {
        true
    }

    #[inline]
    pub(super) const fn before(&self, _: &Event<'_>) -> Option<u64> {
        None
    }

    #[inline]
    pub(super) const fn after(&self, _: Option<u64>) {}

    #[inline]
    pub(super) const fn passed_space(&self, _: &str) {}

    #[inline]
    pub(super) const fn saw_root(&self) {}

    #[inline]
    pub(super) const fn saw_node(&self, _: &Subject, _: bool) {}

    #[inline]
    pub(super) const fn saw_node_end(&self, _: &Subject) {}

    #[inline]
    pub(super) const fn saw_property(&self) {}

    #[inline]
    pub(super) const fn saw_resource(&self, _: &Triple) {}

    #[inline]
    pub(super) const fn saw_term(&self) {}

    #[inline]
    pub(super) const fn saw_term_end(&self, _: &Triple) {}

    #[inline]
    pub(super) const fn saw_property_end(&self, _: Option<&Triple>) {}

    #[inline]
    pub(super) const fn saw_collection_end(&self, _: &Collection, _: &Triple) {}
}
