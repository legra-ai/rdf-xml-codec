//! The division of the caller's memory budget over the working buffers.

use memory_budget::reader::{LengthHint, MemoryBudget, MemoryBudgetError};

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
    /// The smallest budget: a 512-byte input buffer and no name cache.
    pub(crate) const MINIMUM: MemoryBudget = MemoryBudget::new(Self::MIN_INPUT);
    /// The first input buffer and a full name cache.
    pub(crate) const DEFAULT: MemoryBudget =
        MemoryBudget::new(Self::FIRST_INPUT + Self::MAX_NAME_CACHE);

    /// The division of [`Self::DEFAULT`].
    pub(crate) const DEFAULT_PLAN: Self = Self {
        first_input: Self::FIRST_INPUT,
        max_input: Self::FIRST_INPUT,
        name_cache: Self::MAX_NAME_CACHE,
    };

    const MIN_INPUT: usize = 512;
    /// The first buffer for a source of unknown length.
    const FIRST_INPUT: usize = 4096;
    /// Room for 32 names of ordinary length.
    const MAX_NAME_CACHE: usize = 8192;

    /// Divide `budget`, refused below [`Self::MINIMUM`].
    ///
    /// Names take two thirds until the cache has room for all it may
    /// remember, because expanding names again costs far more time than
    /// reading in smaller pieces; the input buffer gets everything else.
    pub(crate) const fn try_new(budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        let bytes = match budget.at_least(Self::MINIMUM) {
            Ok(budget) => budget.bytes(),
            Err(error) => return Err(error),
        };
        let share = bytes - bytes.div_ceil(3);
        let name_cache = min(min(share, Self::MAX_NAME_CACHE), bytes - Self::MIN_INPUT);
        let max_input = bytes - name_cache;
        Ok(Self {
            first_input: min(Self::FIRST_INPUT, max_input),
            max_input,
            name_cache,
        })
    }

    /// This division with the first input buffer sized for the source.
    pub(crate) const fn hinted(self, hint: LengthHint) -> Self {
        Self {
            first_input: max(hint.input_buffer(self.max_input), Self::MIN_INPUT),
            ..self
        }
    }
}

const fn min(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

const fn max(a: usize, b: usize) -> usize {
    if a > b { a } else { b }
}

#[cfg(test)]
mod tests {
    use super::{LengthHint, MemoryBudget, MemoryPlan};

    fn plan(bytes: usize, hint: Option<u64>) -> (usize, usize, usize) {
        let plan = MemoryPlan::try_new(MemoryBudget::new(bytes)).unwrap();
        let plan = hint.map_or(plan, |length| plan.hinted(LengthHint::new(length)));
        (plan.first_input, plan.max_input, plan.name_cache)
    }

    #[test]
    fn a_budget_below_the_minimum_is_refused() {
        let error = MemoryPlan::try_new(MemoryBudget::new(511)).unwrap_err();
        assert_eq!(error.requested().bytes(), 511);
        assert_eq!(error.minimum().bytes(), 512);
        assert!(MemoryPlan::try_new(MemoryPlan::MINIMUM).is_ok());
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
        assert_eq!(MemoryPlan::DEFAULT.bytes(), 12 * 1024);
        assert_eq!(plan(12 * 1024, None), (4096, 4096, 8192));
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
