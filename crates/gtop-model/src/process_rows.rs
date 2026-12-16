//! Process row tiers: how tall each row is and when a CPU value blinks.

pub const TOP_ROWS: usize = 10;

pub const BLINK_CPU: f32 = 400.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowTier {
    Priority,
    Remaining,
}

pub fn row_tier(row: usize) -> RowTier {
    if row < TOP_ROWS {
        RowTier::Priority
    } else {
        RowTier::Remaining
    }
}

#[cfg(test)]
mod pure_tests {
    use super::*;
    #[test]
    fn classifies_the_current_order_top_ten() {
        assert_eq!(row_tier(0), RowTier::Priority);
        assert_eq!(row_tier(TOP_ROWS - 1), RowTier::Priority);
        assert_eq!(row_tier(TOP_ROWS), RowTier::Remaining);
    }
}
