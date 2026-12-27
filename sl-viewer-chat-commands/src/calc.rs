//! The chat bar's calculator, the reference's `LLCalc` (`llcalc.cpp`,
//! `llcalcparser.h`): one arithmetic expression over single-precision floats.
//!
//! The grammar, a recursive-descent rendering of the reference's Spirit
//! grammar:
//!
//! ```text
//! statement  := ['='] expression END
//! expression := term (('+' | '-') term)*
//! term       := power (('*' | '/' | '%') power)*
//! power      := unary ('^' unary)*            (left-associative)
//! unary      := ['+'] factor | '-' factor
//! factor     := number | '(' expression ')' | function | constant
//! ```
//!
//! The functions are `SIN`, `COS`, `TAN`, `ASIN`, `ACOS` and `ATAN` in
//! degrees, their radian twins `SINR` … `ATANR`, `SQRT`, `LOG` (natural),
//! `EXP`, `ABS`, `FLR`, `CEIL`, and the two-argument `ATAN2`, `MIN` and `MAX`;
//! the constants are `PI`, `TWO_PI`, `PI_BY_TWO`, `SQRT_TWO_PI`, `SQRT2`,
//! `SQRT3`, `DEG_TO_RAD`, `RAD_TO_DEG` and `GRAVITY`. A factor that comes out
//! as NaN is a domain error, as there. The expression is upper-cased first, so
//! names are case-insensitive.
//!
//! Deliberately not here: the reference's variables. It shares one variable
//! table with the build floater's spinners (`PX`, `SY`, …), so a chat
//! calculation could read whatever the last edited field left behind; here a
//! calculation sees the constants only.

/// The named constants, the reference's `LLCalc` constructor table.
const CONSTANTS: [(&str, f32); 9] = [
    ("PI", core::f32::consts::PI),
    ("TWO_PI", core::f32::consts::TAU),
    ("PI_BY_TWO", core::f32::consts::FRAC_PI_2),
    ("SQRT_TWO_PI", 2.506_628_3),
    ("SQRT2", core::f32::consts::SQRT_2),
    ("SQRT3", 1.732_050_8),
    ("DEG_TO_RAD", 0.017_453_292),
    ("RAD_TO_DEG", 57.295_78),
    ("GRAVITY", -9.8),
];

/// Why an expression has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::module_name_repetitions,
    reason = "re-exported beside the other commands' types, where a bare \
              Error would say nothing"
)]
pub enum CalcError {
    /// The text is not an expression, or has text left after one.
    Syntax,
    /// A name that is neither a constant nor a function.
    UnknownSymbol,
    /// A factor whose value is not a number (`SQRT(-1)`, `ACOS(2)`).
    Domain,
}

/// Evaluate `expression`, the reference's `LLCalc::evalString`.
///
/// # Errors
///
/// [`CalcError`] when the expression does not parse or a factor is out of
/// its domain.
pub fn evaluate(expression: &str) -> Result<f32, CalcError> {
    let upper = expression.to_ascii_uppercase();
    let mut parser = Parser {
        text: upper.as_bytes(),
        at: 0,
    };
    parser.skip_space();
    if parser.peek() == Some(b'=') {
        parser.bump();
    }
    let value = parser.expression()?;
    parser.skip_space();
    if parser.peek().is_some() {
        return Err(CalcError::Syntax);
    }
    Ok(value)
}

/// How many `RAND(min,max)` a calculation may hold (the reference's loop
/// limit, for performance).
const MAX_RANDS: usize = 5;

/// The largest magnitude a `RAND` bound may have.
const RAND_LIMIT: i32 = 10_000;

/// `expression` (already upper-cased) with each `RAND(min,max)` replaced by a
/// number drawn from `draw` (which answers a number below its argument),
/// and the `RAND(…)` texts that were out of range, which read as `0` — the
/// chat bar's calculator's pre-pass. As there, the bounds read as `atoi`
/// reads them and the text replaced is the bounds written back, so a
/// `RAND(05,10)` is found but never replaced; at most five tries are
/// made.
pub fn substitute_rand(
    expression: &str,
    mut draw: impl FnMut(u32) -> u32,
) -> (String, Vec<String>) {
    let mut text = expression.to_owned();
    let mut refused = Vec::new();
    for _attempt in 0..MAX_RANDS {
        let Some((low, high)) = find_rand(&text) else {
            break;
        };
        let look_for = format!("RAND({low},{high})");
        let Some(at) = text.find(&look_for) else {
            continue;
        };
        let number =
            if high > low && (-RAND_LIMIT..=RAND_LIMIT).contains(&low) && high <= RAND_LIMIT {
                let span = u32::try_from(high.saturating_sub(low).saturating_add(1)).unwrap_or(1);
                low.saturating_add(i32::try_from(draw(span)).unwrap_or(0))
            } else {
                refused.push(look_for.clone());
                0
            };
        text.replace_range(at..at.saturating_add(look_for.len()), &number.to_string());
    }
    (text, refused)
}

/// The bounds of the first `RAND(<digits and minus>,<digits and minus>)` in
/// `text`, each read as `atoi` reads it.
fn find_rand(text: &str) -> Option<(i32, i32)> {
    let mut from = 0;
    while let Some(offset) = text.get(from..)?.find("RAND(") {
        let start = from.saturating_add(offset).saturating_add("RAND(".len());
        let rest = text.get(start..)?;
        let is_bound = |c: char| c.is_ascii_digit() || c == '-';
        let first_len = rest.find(|c: char| !is_bound(c)).unwrap_or(rest.len());
        let (first, after_first) = rest.split_at(first_len);
        if let Some(after_comma) = after_first.strip_prefix(',')
            && !first.is_empty()
        {
            let second_len = after_comma
                .find(|c: char| !is_bound(c))
                .unwrap_or(after_comma.len());
            let (second, after_second) = after_comma.split_at(second_len);
            if !second.is_empty() && after_second.starts_with(')') {
                return Some((atoi(first), atoi(second)));
            }
        }
        from = start;
    }
    None
}

/// `atoi`: the leading integer, `0` when there is none.
fn atoi(text: &str) -> i32 {
    crate::parse::leading_int(text).unwrap_or(0)
}

/// Format `value` as the reference's `std::ostream << F32` does: `%g` with
/// six significant digits (`4`, `0.333333`, `1.23457e+06`, `1e-05`).
#[must_use]
pub fn format_float(value: f32) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    // Round to six significant digits first: the exponent `%g` decides by is
    // the one of the rounded value.
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .unwrap_or((scientific.as_str(), "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-4..6).contains(&exponent) {
        let decimals = usize::try_from(5_i32.saturating_sub(exponent)).unwrap_or(0);
        strip_fraction_zeros(&format!("{value:.decimals$}")).to_owned()
    } else {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!(
            "{}e{sign}{:02}",
            strip_fraction_zeros(mantissa),
            exponent.unsigned_abs()
        )
    }
}

/// `text` without the trailing zeros of its fraction, and without the point
/// when nothing is left after it.
fn strip_fraction_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

/// The recursive-descent parser over the upper-cased expression's bytes.
struct Parser<'a> {
    /// The expression.
    text: &'a [u8],
    /// The next byte to read.
    at: usize,
}

impl Parser<'_> {
    /// The next byte, if any.
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    /// Step over the next byte.
    const fn bump(&mut self) {
        self.at = self.at.saturating_add(1);
    }

    /// Step over whitespace, the reference's `space_p` skipper.
    fn skip_space(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
            self.bump();
        }
    }

    /// Step over `byte` (after whitespace) when it is next.
    fn eat(&mut self, byte: u8) -> bool {
        self.skip_space();
        if self.peek() == Some(byte) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// `expression := term (('+' | '-') term)*`.
    fn expression(&mut self) -> Result<f32, CalcError> {
        let mut value = self.term()?;
        loop {
            if self.eat(b'+') {
                value += self.term()?;
            } else if self.eat(b'-') {
                value -= self.term()?;
            } else {
                return Ok(value);
            }
        }
    }

    /// `term := power (('*' | '/' | '%') power)*`.
    fn term(&mut self) -> Result<f32, CalcError> {
        let mut value = self.power()?;
        loop {
            if self.eat(b'*') {
                value *= self.power()?;
            } else if self.eat(b'/') {
                value /= self.power()?;
            } else if self.eat(b'%') {
                value %= self.power()?;
            } else {
                return Ok(value);
            }
        }
    }

    /// `power := unary ('^' unary)*`, left-associative as the reference's.
    fn power(&mut self) -> Result<f32, CalcError> {
        let mut value = self.unary()?;
        while self.eat(b'^') {
            value = value.powf(self.unary()?);
        }
        Ok(value)
    }

    /// `unary := ['+'] factor | '-' factor`.
    fn unary(&mut self) -> Result<f32, CalcError> {
        if self.eat(b'-') {
            return Ok(-self.factor()?);
        }
        let _plus = self.eat(b'+');
        self.factor()
    }

    /// `factor := number | group | function | constant`, refused when it
    /// comes out as NaN.
    fn factor(&mut self) -> Result<f32, CalcError> {
        self.skip_space();
        let value = match self.peek() {
            Some(byte) if byte.is_ascii_digit() || byte == b'.' => self.number()?,
            Some(b'(') => {
                self.bump();
                let value = self.expression()?;
                if !self.eat(b')') {
                    return Err(CalcError::Syntax);
                }
                value
            }
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' => self.named()?,
            _other => return Err(CalcError::Syntax),
        };
        if value.is_nan() {
            return Err(CalcError::Domain);
        }
        Ok(value)
    }

    /// An unsigned real, Spirit's `ureal_p`: digits with an optional fraction
    /// and exponent, or a fraction alone (`.5`).
    fn number(&mut self) -> Result<f32, CalcError> {
        let start = self.at;
        let mut digits = self.digits();
        if self.peek() == Some(b'.') {
            self.bump();
            digits = digits.saturating_add(self.digits());
        }
        if digits == 0 {
            return Err(CalcError::Syntax);
        }
        let mantissa_end = self.at;
        if self.peek() == Some(b'E') {
            self.bump();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            if self.digits() == 0 {
                // `2E` is the number 2 followed by a name.
                self.at = mantissa_end;
            }
        }
        self.slice(start)
            .parse::<f32>()
            .map_err(|_unparsable| CalcError::Syntax)
    }

    /// Step over a run of digits, answering how many there were.
    fn digits(&mut self) -> usize {
        let mut count = 0_usize;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.bump();
            count = count.saturating_add(1);
        }
        count
    }

    /// The text from `start` to the cursor.
    fn slice(&self, start: usize) -> &str {
        self.text
            .get(start..self.at)
            .and_then(|bytes| core::str::from_utf8(bytes).ok())
            .unwrap_or("")
    }

    /// A name: a function when a `(` follows and it is one, else a constant.
    fn named(&mut self) -> Result<f32, CalcError> {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            self.bump();
        }
        let name = self.slice(start).to_owned();
        let after_name = self.at;
        if self.eat(b'(') {
            if let Some(function) = unary_function(&name) {
                let argument = self.expression()?;
                if !self.eat(b')') {
                    return Err(CalcError::Syntax);
                }
                return Ok(function(argument));
            }
            if let Some(function) = binary_function(&name) {
                let first = self.expression()?;
                if !self.eat(b',') {
                    return Err(CalcError::Syntax);
                }
                let second = self.expression()?;
                if !self.eat(b')') {
                    return Err(CalcError::Syntax);
                }
                return Ok(function(first, second));
            }
            self.at = after_name;
        }
        CONSTANTS
            .iter()
            .find(|(constant, _value)| *constant == name)
            .map(|(_constant, value)| *value)
            .ok_or(CalcError::UnknownSymbol)
    }
}

/// The one-argument function `name` names, if any.
fn unary_function(name: &str) -> Option<fn(f32) -> f32> {
    let function: fn(f32) -> f32 = match name {
        "SIN" => |a| a.to_radians().sin(),
        "COS" => |a| a.to_radians().cos(),
        "TAN" => |a| a.to_radians().tan(),
        "ASIN" => |a| a.asin().to_degrees(),
        "ACOS" => |a| a.acos().to_degrees(),
        "ATAN" => |a| a.atan().to_degrees(),
        "SINR" => f32::sin,
        "COSR" => f32::cos,
        "TANR" => f32::tan,
        "ASINR" => f32::asin,
        "ACOSR" => f32::acos,
        "ATANR" => f32::atan,
        "SQRT" => f32::sqrt,
        "LOG" => f32::ln,
        "EXP" => f32::exp,
        "ABS" => f32::abs,
        "FLR" => f32::floor,
        "CEIL" => f32::ceil,
        _other => return None,
    };
    Some(function)
}

/// The two-argument function `name` names, if any.
fn binary_function(name: &str) -> Option<fn(f32, f32) -> f32> {
    let function: fn(f32, f32) -> f32 = match name {
        "ATAN2" => f32::atan2,
        "MIN" => f32::min,
        "MAX" => f32::max,
        _other => return None,
    };
    Some(function)
}

#[cfg(test)]
mod tests {
    use super::{CalcError, evaluate, format_float, substitute_rand};
    use pretty_assertions::assert_eq;

    /// `RAND(min,max)` is drawn from the inclusive range; out-of-range or
    /// reversed bounds read as `0` and are named; a bound written with a
    /// leading zero is found but never replaced.
    #[test]
    fn rand_is_substituted() {
        let mut spans = Vec::new();
        let (text, refused) = substitute_rand("RAND(1,6)+RAND(5,2)", |span| {
            spans.push(span);
            span.saturating_sub(1)
        });
        assert_eq!(text, "6+0");
        assert_eq!(refused, vec!["RAND(5,2)".to_owned()]);
        assert_eq!(spans, vec![6]);
        let (text, refused) = substitute_rand("RAND(05,10)", |_span| 0);
        assert_eq!((text.as_str(), refused.len()), ("RAND(05,10)", 0));
        let (text, _refused) = substitute_rand("RAND(-3,-1)*2", |_span| 1);
        assert_eq!(text, "-2*2");
        assert_eq!(calc(&text), Ok("-4".to_owned()));
    }

    /// The formatted value of `expression`, or its error.
    fn calc(expression: &str) -> Result<String, CalcError> {
        evaluate(expression).map(format_float)
    }

    /// Precedence and associativity follow the reference's grammar.
    #[test]
    fn precedence_and_associativity() {
        assert_eq!(calc("2+3*4"), Ok("14".to_owned()));
        assert_eq!(calc("(2+3)*4"), Ok("20".to_owned()));
        assert_eq!(calc("2^3^2"), Ok("64".to_owned()));
        assert_eq!(calc("-2^2"), Ok("4".to_owned()));
        assert_eq!(calc("2^-1"), Ok("0.5".to_owned()));
        assert_eq!(calc("10 % 4"), Ok("2".to_owned()));
        assert_eq!(calc("= 7 - 2 - 1"), Ok("4".to_owned()));
        assert_eq!(calc("1/3"), Ok("0.333333".to_owned()));
    }

    /// Functions take degrees unless their name ends in `R`; names are
    /// case-insensitive.
    #[test]
    fn functions_and_constants() {
        assert_eq!(calc("sin(30)"), Ok("0.5".to_owned()));
        assert_eq!(calc("ASIN(1)"), Ok("90".to_owned()));
        assert_eq!(calc("cosr(0)"), Ok("1".to_owned()));
        assert_eq!(calc("max(2, 7) + min(2,7)"), Ok("9".to_owned()));
        assert_eq!(calc("flr(2.7) + ceil(2.2)"), Ok("5".to_owned()));
        assert_eq!(calc("pi"), Ok("3.14159".to_owned()));
        assert_eq!(calc("gravity"), Ok("-9.8".to_owned()));
        assert_eq!(calc("sqrt (16)"), Ok("4".to_owned()));
    }

    /// Malformed text, an unknown name and a NaN factor are each refused.
    #[test]
    fn refusals() {
        assert_eq!(calc("2+"), Err(CalcError::Syntax));
        assert_eq!(calc("(2"), Err(CalcError::Syntax));
        assert_eq!(calc("2 2"), Err(CalcError::Syntax));
        assert_eq!(calc("--2"), Err(CalcError::Syntax));
        assert_eq!(calc("hello"), Err(CalcError::UnknownSymbol));
        assert_eq!(calc("sinx(3)"), Err(CalcError::UnknownSymbol));
        assert_eq!(calc("sqrt(-1)"), Err(CalcError::Domain));
        assert_eq!(calc(""), Err(CalcError::Syntax));
    }

    /// Numbers take fractions and exponents.
    #[test]
    fn numbers() {
        assert_eq!(calc(".5 + 1."), Ok("1.5".to_owned()));
        assert_eq!(calc("1e3"), Ok("1000".to_owned()));
        assert_eq!(calc("2.5E-1"), Ok("0.25".to_owned()));
    }

    /// The output is `%g` with six significant digits.
    #[test]
    fn formatting_matches_the_stream_output() {
        assert_eq!(format_float(4.0), "4");
        assert_eq!(format_float(1_234_567.0), "1.23457e+06");
        assert_eq!(format_float(0.000_01), "1e-05");
        assert_eq!(format_float(0.000_123_4), "0.0001234");
        assert_eq!(format_float(123_456.0), "123456");
        assert_eq!(format_float(999_999.9), "1e+06");
        assert_eq!(format_float(-2.5), "-2.5");
        assert_eq!(format_float(f32::INFINITY), "inf");
    }
}
