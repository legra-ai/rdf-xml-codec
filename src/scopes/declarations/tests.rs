//! Beyond a few declarations every search goes through the index, which must
//! answer as a search of the whole stack does.

use iri_namespace::PrefixLabel;
use iri_rfc3987::IriRef;

use super::{Declarations, Scoped};

fn scoped(depth: usize, label: &str, namespace: &str) -> Scoped {
    let label = PrefixLabel::try_new(label.to_owned()).unwrap();
    let namespace =
        (!namespace.is_empty()).then(|| IriRef::parse_owned(namespace.to_owned()).unwrap());
    Scoped::new(depth, label, namespace)
}

/// The inherited bindings by definition: replayed one declaration at a time.
fn replayed(declarations: &Declarations, depth: usize) -> Vec<(&str, &str)> {
    let mut bindings: Vec<(&str, &str, usize)> = Vec::new();
    for scoped in &declarations.stack {
        let label = scoped.label().as_str();
        let position = bindings.iter().position(|(known, ..)| *known == label);
        match (scoped.namespace(), position) {
            (Some(namespace), Some(at)) => bindings[at] = (label, namespace, scoped.depth),
            (Some(namespace), None) => bindings.push((label, namespace, scoped.depth)),
            (None, Some(at)) => drop(bindings.remove(at)),
            (None, None) => {}
        }
    }
    let inherited = bindings.into_iter().filter(|(.., at)| *at != depth);
    inherited
        .map(|(label, namespace, _)| (label, namespace))
        .collect()
}

fn check(declarations: &Declarations, depth: usize, labels: &[String]) {
    for label in labels {
        let last = declarations
            .stack
            .iter()
            .rposition(|scoped| scoped.label().as_str() == label);
        assert_eq!(declarations.find(label), last, "{label:?}");
    }
    let inherited: Vec<_> = declarations
        .inherited(depth)
        .map(|scoped| (scoped.label().as_str(), scoped.namespace().unwrap()))
        .collect();
    assert_eq!(inherited, replayed(declarations, depth));
}

#[test]
fn few_and_many_declarations_are_found_alike() {
    // The default namespace is the label that may be undeclared.
    let labels: Vec<_> = std::iter::once(String::new())
        .chain((0..40).map(|number| format!("p{number}")))
        .collect();
    let mut declarations = Declarations::new(Vec::new());
    // How many declarations each open element makes.
    let elements = [1, 3, 0, 9, 5, 41, 2, 17, 0, 1];
    let mut step = 0;
    for round in 0..3 {
        for (depth, &count) in (1..).zip(&elements) {
            for place in 0..count {
                step += 1;
                let label = &labels[(round * 7 + depth * 5 + place * 3) % labels.len()];
                let namespace = if label.is_empty() && step % 2 == 0 {
                    String::new()
                } else {
                    format!("urn:{step}:")
                };
                declarations.push(scoped(depth, label, &namespace));
            }
            check(&declarations, depth, &labels);
        }
        for (place, &count) in elements.iter().enumerate().rev() {
            let depth = place + 1;
            assert_eq!(declarations.leave(depth), count > 0);
            check(&declarations, depth - 1, &labels);
        }
        assert_eq!(declarations.len(), 0);
    }
}

#[test]
fn many_declarations_are_never_searched_one_after_another() {
    let mut declarations = Declarations::new(Vec::new());
    for number in 0..10_000 {
        assert_eq!(
            declarations.index.is_some(),
            number > Declarations::MAX_SCANNED
        );
        declarations.push(scoped(number, &format!("p{}", number % 5000), "urn:n:"));
    }
    let index = declarations.index.as_ref().unwrap();
    assert_eq!((index.innermost.len(), index.hidden.len()), (5000, 10_000));
    assert_eq!(declarations.find("p7"), Some(5007));
    assert_eq!(declarations.find("q"), None);
}
