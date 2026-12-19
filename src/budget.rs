//! The caller's budget for the reader's working memory, and its division.

/// The bytes one reader may hold in its two working buffers: the input
/// buffer and the cache of expanded element and attribute names.
///
/// The budget is *not* a cap on the reader's whole heap. It covers what the
/// reader chooses to hold to go faster. What a document forces it to hold
/// comes on top, each part under its own limit: an XML event longer than
/// the input buffer, literal text, the state of open elements, namespace
/// declarations, entity declarations, and the `rdf:ID` values seen. The
/// README lists every part.
///
/// The default, 12 KiB, is a 4 KiB input buffer and a name cache of up to
/// 8 KiB. The cache fills only as a document uses distinct names.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MemoryBudget(usize);

/// A budget below [`MemoryBudget::MINIMUM`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("a memory budget of {requested} bytes is below the minimum of {minimum} bytes")]
pub struct MemoryBudgetError {
    /// The refused number of bytes.
    pub requested: usize,
    /// The bytes of [`MemoryBudget::MINIMUM`].
    pub minimum: usize,
}

impl MemoryBudget {
    /// The smallest budget: a 512-byte input buffer and no name cache.
    pub const MINIMUM: Self = Self(MemoryPlan::MIN_INPUT);

    /// A budget of `bytes`, refused below [`MemoryBudget::MINIMUM`].
    pub const fn try_new(bytes: usize) -> Result<Self, MemoryBudgetError> {
        if bytes < Self::MINIMUM.0 {
            return Err(MemoryBudgetError {
                requested: bytes,
                minimum: Self::MINIMUM.0,
            });
        }
        Ok(Self(bytes))
    }

    /// The budgeted bytes.
    pub const fn bytes(self) -> usize {
        self.0
    }

    /// Divide the budget, given the source's expected length if known.
    ///
    /// Names take two thirds until the cache has room for all it may
    /// remember, because expanding names again costs far more time than
    /// reading in smaller pieces; the input buffer gets everything else.
    pub(crate) const fn plan(self, length_hint: Option<u64>) -> MemoryPlan {
        let share = self.0 - self.0.div_ceil(3);
        let name_cache = min(
            min(share, MemoryPlan::MAX_NAME_CACHE),
            self.0 - MemoryPlan::MIN_INPUT,
        );
        let max_input = self.0 - name_cache;
        let first = match length_hint {
            // One byte more than the source, so that reading all of it
            // does not look like a source with more to give.
            Some(length) if length < max_input as u64 => length as usize + 1,
            Some(_) => max_input,
            None => MemoryPlan::FIRST_INPUT,
        };
        MemoryPlan {
            first_input: min(max(first, MemoryPlan::MIN_INPUT), max_input),
            max_input,
            name_cache,
        }
    }
}

impl Default for MemoryBudget {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl MemoryBudget {
    pub(crate) const DEFAULT: Self = Self(MemoryPlan::FIRST_INPUT + MemoryPlan::MAX_NAME_CACHE);
}

/// How a reader divides its [`MemoryBudget`], in bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct MemoryPlan {
    /// The input buffer before the source has filled it.
    pub(crate) first_input: usize,
    /// The size up to which reads that fill the input buffer double it.
    pub(crate) max_input: usize,
    /// The most the name cache may hold; `max_input + name_cache` is the
    /// budget.
    pub(crate) name_cache: usize,
}

impl MemoryPlan {
    const MIN_INPUT: usize = 512;
    /// The first buffer for a source of unknown length.
    const FIRST_INPUT: usize = 4096;
    /// Room for 32 names of ordinary length.
    const MAX_NAME_CACHE: usize = 8192;
}

const fn min(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

const fn max(a: usize, b: usize) -> usize {
    if a > b { a } else { b }
}

#[cfg(test)]
mod tests {
    use super::{MemoryBudget, MemoryBudgetError, MemoryPlan};

    fn plan(bytes: usize, hint: Option<u64>) -> (usize, usize, usize) {
        let MemoryPlan {
            first_input,
            max_input,
            name_cache,
        } = MemoryBudget::try_new(bytes).unwrap().plan(hint);
        (first_input, max_input, name_cache)
    }

    #[test]
    fn a_budget_below_the_minimum_is_refused() {
        let refused = MemoryBudgetError {
            requested: 511,
            minimum: 512,
        };
        assert_eq!(MemoryBudget::try_new(511), Err(refused));
        assert_eq!(MemoryBudget::try_new(512), Ok(MemoryBudget::MINIMUM));
    }

    #[test]
    fn budgets_are_divided_between_input_and_names() {
        assert_eq!(plan(512, None), (512, 512, 0));
        assert_eq!(plan(1024, None), (512, 512, 512));
        assert_eq!(plan(4096, None), (1366, 1366, 2730));
        assert_eq!(plan(12 * 1024, None), (4096, 4096, 8192));
        assert_eq!(plan(64 * 1024, None), (4096, 56 * 1024, 8192));
    }

    #[test]
    fn the_default_is_a_four_kibibyte_input_buffer_and_a_full_cache() {
        assert_eq!(MemoryBudget::default().bytes(), 12 * 1024);
    }

    #[test]
    fn a_length_hint_sets_only_the_first_buffer() {
        assert_eq!(plan(64 * 1024, Some(0)), (512, 56 * 1024, 8192));
        assert_eq!(plan(64 * 1024, Some(2000)), (2001, 56 * 1024, 8192));
        assert_eq!(
            plan(64 * 1024, Some(u64::MAX)),
            (56 * 1024, 56 * 1024, 8192)
        );
        assert_eq!(plan(512, Some(u64::MAX)), (512, 512, 0));
    }

    #[test]
    fn every_plan_spends_exactly_its_budget() {
        for bytes in 512..20_000 {
            for hint in [None, Some(0), Some(3000), Some(u64::MAX)] {
                let (first, max, names) = plan(bytes, hint);
                assert_eq!(max + names, bytes);
                assert!((512..=max).contains(&first));
            }
        }
    }
}
