use std::fmt;

/// A validated JSON number whose decimal spelling has not been rounded to `f64`.
#[derive(Debug, Clone)]
pub struct JsonNumber(String);

impl JsonNumber {
    pub(crate) fn parse(text: &str) -> Result<Self, &'static str> {
        let parts = DecimalParts::parse(text).ok_or("invalid JSON number")?;
        if !text.parse::<f64>().is_ok_and(f64::is_finite) {
            return Err("JSON number is not finite");
        }
        if parts.exponent.is_none() && !parts.digits().all(|digit| digit == b'0') {
            return Err("JSON number exponent is out of range");
        }
        Ok(Self(text.to_owned()))
    }

    pub(crate) fn from_int(value: i64) -> Self {
        Self(value.to_string())
    }

    pub(crate) fn as_i64(&self) -> Option<i64> {
        if let Ok(value) = self.0.parse() {
            return Some(value);
        }
        let parts = DecimalParts::parse(&self.0)?;
        let trailing = parts
            .digits()
            .rev()
            .take_while(|&digit| digit == b'0')
            .count();
        let significant_end = parts.whole.len() + parts.fraction.len() - trailing;
        if significant_end == 0 {
            return Some(0);
        }
        let scale = parts.scale(trailing)?;
        if !(0..=18).contains(&scale) {
            return None;
        }

        // Accumulate in the negative range so i64::MIN remains representable.
        let mut integer = 0_i64;
        for digit in parts.digits().take(significant_end) {
            integer = integer
                .checked_mul(10)?
                .checked_sub(i64::from(digit - b'0'))?;
        }
        for _ in 0..scale {
            integer = integer.checked_mul(10)?;
        }
        if parts.negative {
            Some(integer)
        } else {
            integer.checked_neg()
        }
    }

    pub(crate) fn as_f64(&self) -> f64 {
        self.0.parse().expect("validated JSON number")
    }

    pub(crate) fn equals_float(&self, value: f64) -> bool {
        if let Some(integer) = float_as_i64(value) {
            return self.as_i64() == Some(integer);
        }
        value.is_finite() && equal_decimal(&self.0, &value.to_string())
    }
}

pub(crate) fn float_as_i64(value: f64) -> Option<i64> {
    let lower = i64::MIN as f64;
    ((lower..-lower).contains(&value) && value.fract() == 0.0).then_some(value as i64)
}

impl fmt::Display for JsonNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl PartialEq for JsonNumber {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 || equal_decimal(&self.0, &other.0)
    }
}

struct DecimalParts<'a> {
    negative: bool,
    whole: &'a str,
    fraction: &'a str,
    exponent: Option<i64>,
}

impl<'a> DecimalParts<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        fn digits(text: &str) -> bool {
            !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
        }

        let (mantissa, exponent) = match text.split_once(['e', 'E']) {
            Some((mantissa, exponent)) => {
                if !digits(exponent.strip_prefix(['+', '-']).unwrap_or(exponent)) {
                    return None;
                }
                (mantissa, exponent.parse().ok())
            }
            None => (text, Some(0)),
        };
        let negative = mantissa.starts_with('-');
        let unsigned = mantissa.strip_prefix('-').unwrap_or(mantissa);
        let (whole, fraction) = match unsigned.split_once('.') {
            Some((whole, fraction)) if digits(fraction) => (whole, fraction),
            Some(_) => return None,
            None => (unsigned, ""),
        };
        if !digits(whole) || (whole.starts_with('0') && whole.len() > 1) {
            return None;
        }
        Some(Self {
            negative,
            whole,
            fraction,
            exponent,
        })
    }

    fn digits(&self) -> impl DoubleEndedIterator<Item = u8> + '_ {
        self.whole.bytes().chain(self.fraction.bytes())
    }

    fn scale(&self, trailing_zeros: usize) -> Option<i128> {
        Some(i128::from(self.exponent?) - self.fraction.len() as i128 + trailing_zeros as i128)
    }
}

fn equal_decimal(left: &str, right: &str) -> bool {
    let (Some(left), Some(right)) = (DecimalParts::parse(left), DecimalParts::parse(right)) else {
        return false;
    };
    let leading = |parts: &DecimalParts<'_>| parts.digits().take_while(|&b| b == b'0').count();
    let trailing =
        |parts: &DecimalParts<'_>| parts.digits().rev().take_while(|&b| b == b'0').count();
    let (left_leading, right_leading) = (leading(&left), leading(&right));
    let left_len = left.whole.len() + left.fraction.len() - left_leading;
    let right_len = right.whole.len() + right.fraction.len() - right_leading;
    if left_len == 0 || right_len == 0 {
        return left_len == right_len;
    }

    let (left_trailing, right_trailing) = (trailing(&left), trailing(&right));
    let len = left_len - left_trailing;
    left.negative == right.negative
        && len == right_len - right_trailing
        && left.scale(left_trailing) == right.scale(right_trailing)
        && left
            .digits()
            .skip(left_leading)
            .take(len)
            .eq(right.digits().skip(right_leading).take(len))
}

pub(crate) fn write_string(f: &mut fmt::Formatter<'_>, text: &str) -> fmt::Result {
    f.write_str("\"")?;
    for character in text.chars() {
        match character {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\u{0008}' => f.write_str("\\b")?,
            '\u{000c}' => f.write_str("\\f")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            '\u{0000}'..='\u{001f}' => write!(f, "\\u{:04x}", u32::from(character))?,
            character => std::fmt::Write::write_char(f, character)?,
        }
    }
    f.write_str("\"")
}
