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
    /// The bound namespace name, if any `NCName` like `local` after it gives
    /// an IRI: it is absolute and `local` is ASCII, so that its characters
    /// are allowed everywhere after the authority.
    pub(super) fn namespace_before(&self, local: &str) -> Option<&str> {
        let namespace = self.namespace.as_ref()?;
        let text = &*namespace.text;
        if !namespace.absolute || !local.is_ascii() {
            return None;
        }
        let (_, rest) = text.split_once(':')?;
        let after_authority = rest
            .strip_prefix("//")
            .is_none_or(|rest| rest.bytes().any(|byte| matches!(byte, b'/' | b'?' | b'#')));
        after_authority.then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use iri_namespace::PrefixLabel;
    use iri_rfc3987::{Iri, IriRef};

    use super::Scoped;

    #[test]
    fn a_name_after_an_accepted_namespace_gives_an_iri() {
        let mut accepted = 0;
        for start in [
            "urn:",
            "a:/",
            "http://",
            "http://h",
            "http://u@h:80",
            "x://[::1]",
            "x://1.2.3.4:",
        ] {
            for end in [
                "", "/", "/p", "/%41", "?", "?q", "#", "#f", ":", "//", "/a:b@c",
            ] {
                let text = format!("{start}{end}");
                let Ok(namespace) = IriRef::parse_owned(text.clone()) else {
                    continue;
                };
                let scoped = Scoped::new(
                    1,
                    PrefixLabel::try_new(String::new()).unwrap(),
                    Some(namespace),
                );
                for local in ["b", "_1", "A-b.c_9"] {
                    if let Some(namespace) = scoped.namespace_before(local) {
                        assert_eq!(namespace, text);
                        assert!(
                            Iri::parse_owned(format!("{text}{local}")).is_ok(),
                            "{text}{local}"
                        );
                        accepted += 1;
                    }
                }
                assert!(scoped.namespace_before("\u{e9}").is_none());
            }
        }
        assert!(accepted > 100, "{accepted}");
    }

    #[test]
    fn a_name_is_not_taken_for_part_of_an_address() {
        for namespace in ["http://[::1]", "http://h:80", "relative#", "//h/"] {
            let iri = IriRef::parse_owned(namespace.to_owned()).unwrap();
            let scoped = Scoped::new(1, PrefixLabel::try_new(String::new()).unwrap(), Some(iri));
            assert!(scoped.namespace_before("b").is_none(), "{namespace}");
        }
    }
}
