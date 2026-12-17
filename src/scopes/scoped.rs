//! One namespace declaration of an open element.

use iri_namespace::PrefixLabel;
use iri_rfc3987::IriRef;

/// A declared namespace name, kept as text with its absoluteness so that a
/// declaration costs one small allocation.
struct Namespace {
    text: Box<str>,
    absolute: bool,
}

/// A prefix bound to a namespace, or the default namespace undeclared with
/// `xmlns=""`, made by the element at `depth`.
pub(crate) struct Scoped {
    pub(super) depth: usize,
    label: PrefixLabel<String>,
    namespace: Option<Namespace>,
}

impl Scoped {
    pub(super) fn new(
        depth: usize,
        label: PrefixLabel<String>,
        namespace: Option<IriRef<String>>,
    ) -> Self {
        let namespace = namespace.map(|namespace| Namespace {
            absolute: namespace.has_scheme(),
            text: namespace.into_string().into_boxed_str(),
        });
        Self {
            depth,
            label,
            namespace,
        }
    }

    pub(crate) fn label(&self) -> &PrefixLabel<String> {
        &self.label
    }

    /// The bound namespace name, or `None` for an undeclaration.
    pub(crate) fn namespace(&self) -> Option<&str> {
        self.namespace
            .as_ref()
            .map(|namespace| namespace.text.as_ref())
    }

    /// Whether the bound namespace name is an absolute IRI.
    pub(super) fn is_absolute(&self) -> bool {
        self.namespace
            .as_ref()
            .is_some_and(|namespace| namespace.absolute)
    }
}
