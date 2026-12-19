// SPDX-License-Identifier: AGPL-3.0-or-later

//! Numbers as the Italian interface shows them (`docs/02-UI.md`): a comma for
//! the decimals and the true minus sign «−» for negative values. The unit and
//! the space before it come from the text of the catalogue.

use ricuci_doc::StitchError;

use crate::i18n::tr;

/// Italian text of the engine error that left a shape without stitches.
#[must_use]
pub fn stitch_error_text(err: &StitchError) -> String {
    match err {
        StitchError::ConcaveRegion => tr("props.error_generic").to_owned(),
        StitchError::TooLarge => tr("props.error_too_large").to_owned(),
        StitchError::EmptyGeometry => tr("props.error_empty").to_owned(),
        StitchError::InvalidParameter { .. } => tr("props.error_invalid").to_owned(),
        StitchError::NonFinite => tr("props.error_non_finite").to_owned(),
        StitchError::OpenRegion => tr("props.error_open_region").to_owned(),
        _ => tr("props.error_generic").to_owned(),
    }
}

/// `value` with `decimals` digits, Italian comma and the minus sign «−».
///
/// A value that rounds to zero has no minus sign.
#[must_use]
pub fn number(value: f64, decimals: usize) -> String {
    let limit = 0.5 * 10f64.powi(-(decimals as i32));
    let value = if value.is_finite() && value.abs() < limit {
        0.0
    } else {
        value
    };
    format!("{value:.decimals$}")
        .replace('.', ",")
        .replace('-', "\u{2212}")
}

/// A measurement in millimetres with at most one decimal: `100`, `12,5`.
#[must_use]
pub fn length(value: f64) -> String {
    trim_decimal(&number(value, 1))
}

/// A coordinate in millimetres with one decimal: `12,5`, `−3,0`.
#[must_use]
pub fn coordinate(value: f64) -> String {
    number(value, 1)
}

/// A percentage with at most one decimal, without the sign: `100`, `79,5`.
#[must_use]
pub fn percent(value: f32) -> String {
    trim_decimal(&number(f64::from(value), 1))
}

/// A whole number with the Italian thousands separator: `50.000`, `9302`.
///
/// Four-digit numbers have no separator, as in Italian typography.
#[must_use]
pub fn count(value: usize) -> String {
    let digits = value.to_string();
    if digits.len() <= 4 {
        return digits;
    }
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// The noun of a count, singular for one: «1 punto», «9302 punti».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counted {
    /// Stitches.
    Stitches,
    /// Thread colours.
    Colors,
    /// Colour changes.
    Changes,
}

/// `value` with its noun, in the singular for one and the plural otherwise.
#[must_use]
pub fn counted(value: usize, noun: Counted) -> String {
    use crate::i18n::tr_args;
    let n = count(value);
    let args = [("n", n.as_str())];
    match (noun, value == 1) {
        (Counted::Stitches, true) => tr_args("count.stitches_one", &args),
        (Counted::Stitches, false) => tr_args("count.stitches_many", &args),
        (Counted::Colors, true) => tr_args("count.colors_one", &args),
        (Counted::Colors, false) => tr_args("count.colors_many", &args),
        (Counted::Changes, true) => tr_args("count.changes_one", &args),
        (Counted::Changes, false) => tr_args("count.changes_many", &args),
    }
}

/// Drops a trailing `,0`, so that a round value reads as a whole number.
fn trim_decimal(text: &str) -> String {
    text.strip_suffix(",0").unwrap_or(text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_singular_only_for_one() {
        assert_eq!(counted(1, Counted::Colors), "1 colore");
        assert_eq!(counted(0, Counted::Colors), "0 colori");
        assert_eq!(counted(1, Counted::Changes), "1 cambio");
        assert_eq!(counted(12_345, Counted::Stitches), "12.345 punti");
    }

    #[test]
    fn decimals_use_a_comma() {
        assert_eq!(number(12.5, 1), "12,5");
        assert_eq!(number(0.0, 1), "0,0");
        assert_eq!(number(1234.25, 2), "1234,25");
    }

    #[test]
    fn negative_values_use_the_minus_sign() {
        assert_eq!(coordinate(-3.0), "\u{2212}3,0");
        assert_eq!(coordinate(-0.04), "0,0");
        assert_eq!(number(-8.26, 1), "\u{2212}8,3");
    }

    #[test]
    fn counts_group_thousands_from_five_digits() {
        assert_eq!(count(0), "0");
        assert_eq!(count(9302), "9302");
        assert_eq!(count(50_000), "50.000");
        assert_eq!(count(1_234_567), "1.234.567");
    }

    #[test]
    fn the_concave_error_no_longer_promises_a_future_fill() {
        let text = stitch_error_text(&StitchError::ConcaveRegion);
        assert_eq!(text, tr("props.error_generic"));
        assert!(!text.contains("arriva presto"), "{text}");
    }

    #[test]
    fn lengths_and_percentages_drop_a_zero_decimal() {
        assert_eq!(length(100.0), "100");
        assert_eq!(length(12.5), "12,5");
        assert_eq!(percent(100.0), "100");
        assert_eq!(percent(79.53), "79,5");
        assert_eq!(percent(64.0 * 100.0), "6400");
    }
}
