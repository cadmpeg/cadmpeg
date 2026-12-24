// SPDX-License-Identifier: Apache-2.0
//! Numbers as tables print them, rounded to a count of significant digits.

/// A number with 12 significant digits.
pub(crate) fn number(value: f64) -> String {
    significant(value, 11)
}

/// `value` with `1 + precision` significant digits, trailing zeros removed
/// and `-0` printed as `0`.
pub(crate) fn significant(value: f64, precision: u8) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let scientific = format!("{value:.*e}", usize::from(precision));
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return scientific;
    };
    if (-5..=i32::from(precision)).contains(&exponent) {
        let Ok(decimals) = usize::try_from(i32::from(precision) - exponent) else {
            return scientific;
        };
        let fixed = format!("{value:.decimals$}");
        if fixed.contains('.') {
            fixed.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            fixed
        }
    } else {
        let mantissa = if mantissa.contains('.') {
            mantissa.trim_end_matches('0').trim_end_matches('.')
        } else {
            mantissa
        };
        format!("{mantissa}e{exponent}")
    }
}

#[cfg(test)]
mod tests {
    use super::{number, significant};

    #[test]
    fn numbers_print_with_significant_digits() {
        assert_eq!(significant(1_884.955_592_153_875_8, 11), "1884.95559215");
        assert_eq!(significant(30.0, 11), "30");
        assert_eq!(significant(-0.0, 11), "0");
        assert_eq!(significant(-1.0e-17, 11), "-1e-17");
        assert_eq!(significant(3.7e-13, 0), "4e-13");
        assert_eq!(significant(std::f64::consts::TAU, 11), "6.28318530718");
        assert_eq!(significant(90.000_000_000_001, 5), "90");
        assert_eq!(significant(1.0e15, 11), "1e15");
    }

    #[test]
    fn a_number_keeps_twelve_digits_at_any_size() {
        assert_eq!(number(-6.000_000_000_000_001), "-6");
        assert_eq!(number(3.600_000_000_000_000_5), "3.6");
        assert_eq!(number(20.0), "20");
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(123_456_789.123_456), "123456789.123");
        assert_eq!(number(1_234_567_890_123_456.0), "1.23456789012e15");
        assert_eq!(number(1.234_567_890_123e-15), "1.23456789012e-15");
        assert_eq!(number(1.0e-21), "1e-21");
        assert_eq!(number(-0.0), "0");
    }
}
