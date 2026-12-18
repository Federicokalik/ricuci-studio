// SPDX-License-Identifier: AGPL-3.0-or-later

//! Numbers as the Italian interface shows them (`docs/02-UI.md`): a comma for
//! the decimals and the true minus sign «−» for negative values. The unit and
//! the space before it come from the text of the catalogue.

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

/// Drops a trailing `,0`, so that a round value reads as a whole number.
fn trim_decimal(text: &str) -> String {
    text.strip_suffix(",0").unwrap_or(text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn lengths_and_percentages_drop_a_zero_decimal() {
        assert_eq!(length(100.0), "100");
        assert_eq!(length(12.5), "12,5");
        assert_eq!(percent(100.0), "100");
        assert_eq!(percent(79.53), "79,5");
        assert_eq!(percent(64.0 * 100.0), "6400");
    }
}
