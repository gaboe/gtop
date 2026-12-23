//! Which rows follow the samples.
//!
//! The list keeps rows made above and below its viewport, so a scroll has them
//! ready. Nobody sees those rows, and a refresh would write their cells for
//! nothing. Only the rows in view and [`MARGIN`] more at each side are awake: a
//! row outside keeps what it showed last and reads its process again when a
//! scroll or a re-sort brings it near the viewport, or when it is given another
//! process.

use std::ops::Range;

/// The rows awake beyond each end of the viewport, at least.
const MARGIN: usize = 6;
/// The ends of the awake rows are multiples of this, so a slow scroll does not
/// change them at every row.
const STEP: usize = 8;

/// The rows that follow the samples while the list shows the rows from the first to
/// the last of `viewable`. Every row does until the list says what it shows.
pub(super) fn awake_rows(viewable: Option<(usize, usize)>) -> Range<usize> {
    let Some((first, last)) = viewable else {
        return 0..usize::MAX;
    };
    first.saturating_sub(MARGIN) / STEP * STEP..(last + 1 + MARGIN).next_multiple_of(STEP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_in_view_and_a_margin_around_them_are_awake() {
        for first in 0..100 {
            let last = first + 30;
            let awake = awake_rows(Some((first, last)));
            assert!(awake.start <= first.saturating_sub(MARGIN), "{first}");
            assert!(awake.end > last + MARGIN, "{first}");
            assert!(awake.len() <= 31 + 2 * (MARGIN + STEP), "{first}");
        }
    }

    #[test]
    fn every_row_is_awake_until_the_list_says_what_it_shows() {
        assert_eq!(awake_rows(None), 0..usize::MAX);
    }
}
