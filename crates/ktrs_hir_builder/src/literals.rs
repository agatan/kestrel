//! Literal conversion.
//!
//! Port of `generateConstantExpressionByLiteral` (AbstractRawFirBuilder.kt), `parseCharacter`,
//! `escapedStringToCharacter` (ConversionUtils.kt), `parseNumericLiteral` and
//! `hasIllegallyPositionedUnderscore` (psi/utils/ConstantExpressionUtils.kt) from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust; `java.lang.Long/Double/Float` parsing is
//! emulated.

use ktrs_sema::hir::*;
use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::NodeId;

use crate::Builder;

/// `ConstantValueKind` of a literal node (`toConstantValueKind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ConstKind {
    Int,
    Float,
    Boolean,
    Char,
    Null,
}

fn to_constant_value_kind(kind: SyntaxKind) -> Option<ConstKind> {
    Some(match kind {
        INTEGER_CONSTANT => ConstKind::Int,
        FLOAT_CONSTANT => ConstKind::Float,
        BOOLEAN_CONSTANT => ConstKind::Boolean,
        CHARACTER_CONSTANT => ConstKind::Char,
        NULL => ConstKind::Null,
        _ => return None,
    })
}

/// Result of `parseNumericLiteral`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Number {
    Long(i64),
    Float(f32),
    Double(f64),
}

/// `CharacterWithDiagnostic`.
pub(crate) type CharacterWithDiagnostic = Result<u32, DiagnosticKind>;

impl Builder<'_> {
    /// `generateConstantExpressionByLiteral`.
    pub(crate) fn generate_constant_expression_by_literal(&mut self, expression: NodeId) -> ExprId {
        let text = self.text(expression);
        let source = self.src(expression);
        let report_incorrect_constant =
            |b: &mut Self, kind: DiagnosticKind| b.error_expr(source, Diagnostic::new(kind, format!("Incorrect constant expression: {text}")));
        let Some(constant_kind) = to_constant_value_kind(self.kind(expression)) else {
            return self.error_expr(source, Diagnostic::syntax(format!("Unknown literal type: {text}")));
        };
        let converted: Option<Number> = match constant_kind {
            ConstKind::Int | ConstKind::Float => {
                let is_float = constant_kind == ConstKind::Float;
                if has_illegally_positioned_underscore(text, is_float) {
                    return report_incorrect_constant(self, DiagnosticKind::IllegalUnderscore);
                }
                parse_numeric_literal(text, is_float)
            }
            _ => None,
        };
        match constant_kind {
            ConstKind::Int => {
                let mut diagnostic = DiagnosticKind::IllegalConstExpression;
                let mut number: Option<i64>;
                let kind = match converted {
                    None => {
                        number = None;
                        diagnostic = DiagnosticKind::IntLiteralOutOfRange;
                        LiteralKind::IntegerLiteral
                    }
                    Some(Number::Long(v)) => {
                        if has_unsigned_long_suffix(text) {
                            if text.ends_with('l') {
                                diagnostic = DiagnosticKind::WrongLongSuffix;
                                number = None;
                            } else {
                                number = Some(v);
                            }
                            LiteralKind::UnsignedLong
                        } else if has_long_suffix(text) {
                            if text.ends_with('l') {
                                diagnostic = DiagnosticKind::WrongLongSuffix;
                                number = None;
                            } else {
                                number = Some(v);
                            }
                            LiteralKind::Long
                        } else if has_unsigned_suffix(text) {
                            number = Some(v);
                            LiteralKind::UnsignedIntegerLiteral
                        } else {
                            number = Some(v);
                            LiteralKind::IntegerLiteral
                        }
                    }
                    Some(_) => return report_incorrect_constant(self, DiagnosticKind::IllegalConstExpression),
                };
                if has_leading_zeros(text) {
                    diagnostic = DiagnosticKind::IntLiteralWithLeadingZeros;
                    number = None;
                }
                match number {
                    Some(v) => self.literal(source, kind, LiteralValue::Integer(v)),
                    None => self.error_expr(source, Diagnostic::new(diagnostic, format!("Incorrect integer: {text}"))),
                }
            }
            ConstKind::Float => match converted {
                Some(Number::Float(f)) => self.literal(source, LiteralKind::Float, LiteralValue::Float(f)),
                Some(Number::Double(d)) => self.literal(source, LiteralKind::Double, LiteralValue::Double(d)),
                _ => self.error_expr(source, Diagnostic::new(DiagnosticKind::FloatLiteralOutOfRange, format!("Incorrect double: {text}"))),
            },
            ConstKind::Char => match parse_character(text) {
                Ok(c) => self.literal(source, LiteralKind::Char, LiteralValue::Char(c)),
                Err(d) => self.error_expr(source, Diagnostic::new(d, format!("Incorrect character: {text}"))),
            },
            ConstKind::Boolean => match text {
                "true" => self.literal(source, LiteralKind::Boolean, LiteralValue::Bool(true)),
                "false" => self.literal(source, LiteralKind::Boolean, LiteralValue::Bool(false)),
                // `parseBoolean` throws in Kotlin; only reachable for malformed trees.
                _ => report_incorrect_constant(self, DiagnosticKind::IllegalConstExpression),
            },
            ConstKind::Null => self.literal(source, LiteralKind::Null, LiteralValue::Null),
        }
    }

    pub(crate) fn literal(&mut self, source: Source, kind: LiteralKind, value: LiteralValue) -> ExprId {
        self.expr(source, ExprKind::Literal { kind, value, prefix: None })
    }
}

fn has_leading_zeros(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() > 1 && b[0] == b'0' && (b[1].is_ascii_digit() || b[1] == b'_')
}

fn has_long_suffix(text: &str) -> bool {
    text.ends_with('l') || text.ends_with('L')
}

fn has_unsigned_suffix(text: &str) -> bool {
    text.ends_with('u') || text.ends_with('U')
}

fn has_unsigned_long_suffix(text: &str) -> bool {
    text.ends_with("ul") || text.ends_with("uL") || text.ends_with("Ul") || text.ends_with("UL")
}

fn has_float_suffix(text: &str) -> bool {
    text.ends_with('f') || text.ends_with('F')
}

/// `parseNumericLiteral(text, isFloatingPointLiteral)`.
fn parse_numeric_literal(text: &str, is_floating_point: bool) -> Option<Number> {
    let canonical: String = text.chars().filter(|c| *c != '_').collect();
    if is_floating_point {
        parse_decimal_number_literal(&canonical)
    } else {
        parse_long_numeric_literal(&canonical).map(Number::Long)
    }
}

fn parse_long_numeric_literal(text: &str) -> Option<i64> {
    let (is_unsigned, number) = if has_unsigned_long_suffix(text) {
        (true, &text[..text.len() - 2])
    } else if has_unsigned_suffix(text) {
        (true, &text[..text.len() - 1])
    } else if has_long_suffix(text) {
        (false, &text[..text.len() - 1])
    } else {
        (false, text)
    };
    let (digits, radix) = if let Some(r) = number.strip_prefix("0x").or_else(|| number.strip_prefix("0X")) {
        (r, 16)
    } else if let Some(r) = number.strip_prefix("0b").or_else(|| number.strip_prefix("0B")) {
        (r, 2)
    } else {
        (number, 10)
    };
    if is_unsigned {
        // `Long.parseUnsignedLong` rejects a leading `-`.
        if digits.starts_with('-') {
            return None;
        }
        u64::from_str_radix(digits, radix).ok().map(|v| v as i64)
    } else {
        i64::from_str_radix(digits, radix).ok()
    }
}

fn parse_decimal_number_literal(text: &str) -> Option<Number> {
    if has_float_suffix(text) {
        java_parse_float(&text[..text.len() - 1]).map(Number::Float)
    } else {
        java_parse_double(text).map(Number::Double)
    }
}

/// `java.lang.Double.parseDouble` for the decimal literal syntax of Kotlin (an optional `d`/`D`
/// suffix is accepted as in Java).
fn java_parse_double(text: &str) -> Option<f64> {
    let t = text.trim();
    let t = t.strip_suffix(['d', 'D']).unwrap_or(t);
    if !is_java_decimal(t) {
        return None;
    }
    t.parse::<f64>().ok()
}

fn java_parse_float(text: &str) -> Option<f32> {
    let t = text.trim();
    if !is_java_decimal(t) {
        return None;
    }
    t.parse::<f32>().ok()
}

/// Decimal floating literal accepted by Java (`[+-]digits[.digits][(e|E)[+-]digits]`, at least
/// one digit in the mantissa).
fn is_java_decimal(t: &str) -> bool {
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut mantissa_digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        mantissa_digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            mantissa_digits += 1;
        }
    }
    if mantissa_digits == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    i == b.len()
}

/// `hasIllegallyPositionedUnderscore(text, isFloatingPoint)`.
pub(crate) fn has_illegally_positioned_underscore(text: &str, is_floating_point: bool) -> bool {
    let bad = |s: &str| s.starts_with('_') || s.ends_with('_');
    if !is_floating_point {
        let mut start = 0;
        let mut end = text.len();
        let lower = text.as_bytes();
        if lower.len() >= 2 && lower[0] == b'0' && matches!(lower[1], b'x' | b'X' | b'b' | b'B') {
            start += 2;
        }
        if text.ends_with(['l', 'L']) {
            end = end.saturating_sub(1);
        }
        if start > end {
            return false;
        }
        return bad(&text[start..end]);
    }
    // `([_\d]*)\.?([_\d]*)e?[+-]?([_\d]*)[f]?` with `findAll`; every component is optional and
    // the character classes are disjoint, so greedy matching equals the regex semantics.
    let b = text.as_bytes();
    let digit_or_underscore = |c: u8| c == b'_' || c.is_ascii_digit();
    let mut pos = 0;
    while pos <= b.len() {
        let start = pos;
        let mut i = pos;
        let g1s = i;
        while i < b.len() && digit_or_underscore(b[i]) {
            i += 1;
        }
        let g1 = &text[g1s..i];
        if i < b.len() && b[i] == b'.' {
            i += 1;
        }
        let g2s = i;
        while i < b.len() && digit_or_underscore(b[i]) {
            i += 1;
        }
        let g2 = &text[g2s..i];
        if i < b.len() && b[i] == b'e' {
            i += 1;
        }
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let g3s = i;
        while i < b.len() && digit_or_underscore(b[i]) {
            i += 1;
        }
        let g3 = &text[g3s..i];
        if i < b.len() && b[i] == b'f' {
            i += 1;
        }
        let whole = &text[start..i];
        if bad(whole) || bad(g1) || bad(g2) || bad(g3) {
            return true;
        }
        pos = if i == start { i + 1 } else { i };
        // `findAll` continues after an empty match at the end; stop there.
        if i == b.len() && i == start {
            break;
        }
    }
    false
}

/// `String.parseCharacter()`.
pub(crate) fn parse_character(text: &str) -> CharacterWithDiagnostic {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() < 2 || chars[0] != '\'' || chars[chars.len() - 1] != '\'' {
        return Err(DiagnosticKind::IncorrectCharacterLiteral);
    }
    let inner: String = chars[1..chars.len() - 1].iter().collect();
    let utf16: Vec<u16> = inner.encode_utf16().collect();
    if utf16.is_empty() {
        return Err(DiagnosticKind::EmptyCharacterLiteral);
    }
    if utf16[0] != b'\\' as u16 {
        if utf16.len() == 1 {
            Ok(utf16[0] as u32)
        } else {
            Err(DiagnosticKind::TooManyCharactersInCharacterLiteral)
        }
    } else {
        escaped_string_to_character(&inner)
    }
}

/// `escapedStringToCharacter(text)`.
pub(crate) fn escaped_string_to_character(text: &str) -> CharacterWithDiagnostic {
    let Some(escape) = text.strip_prefix('\\') else { return Err(DiagnosticKind::IllegalEscape) };
    let utf16: Vec<u16> = escape.encode_utf16().collect();
    match utf16.len() {
        0 => Err(DiagnosticKind::IllegalEscape),
        1 => translate_escape(utf16[0]),
        5 if utf16[0] == b'u' as u16 => {
            // `toIntOrNull(16)` accepts a sign; `toChar()` keeps the low 16 bits.
            match i32::from_str_radix(&escape[1..], 16) {
                Ok(v) => Ok((v as u32) & 0xFFFF),
                Err(_) => Err(DiagnosticKind::IllegalEscape),
            }
        }
        _ => Err(DiagnosticKind::IllegalEscape),
    }
}

fn translate_escape(c: u16) -> CharacterWithDiagnostic {
    let c = char::from_u32(c as u32).unwrap_or('\0');
    Ok(match c {
        't' => '\t' as u32,
        'b' => 0x08,
        'n' => '\n' as u32,
        'r' => '\r' as u32,
        '\'' => '\'' as u32,
        '"' => '"' as u32,
        '\\' => '\\' as u32,
        '$' => '$' as u32,
        _ => return Err(DiagnosticKind::IllegalEscape),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(parse_numeric_literal("1_000", false), Some(Number::Long(1000)));
        assert_eq!(parse_numeric_literal("0xFF", false), Some(Number::Long(255)));
        assert_eq!(parse_numeric_literal("0b101L", false), Some(Number::Long(5)));
        assert_eq!(parse_numeric_literal("0xFFFF_FFFF_FFFF_FFFFuL", false), Some(Number::Long(-1)));
        assert_eq!(parse_numeric_literal("9223372036854775808", false), None);
        assert_eq!(parse_numeric_literal("1.5f", true), Some(Number::Float(1.5)));
        assert_eq!(parse_numeric_literal("1e3", true), Some(Number::Double(1000.0)));
        assert_eq!(parse_numeric_literal(".5", true), Some(Number::Double(0.5)));
        assert!(has_illegally_positioned_underscore("1_", false));
        assert!(has_illegally_positioned_underscore("0x_1", false));
        assert!(!has_illegally_positioned_underscore("1_0L", false));
        assert!(has_illegally_positioned_underscore("1_.0", true));
        assert!(has_illegally_positioned_underscore("1.0_e5", true));
        assert!(!has_illegally_positioned_underscore("1_0.0_1e1_0f", true));
        assert!(has_leading_zeros("01"));
        assert!(!has_leading_zeros("0"));
    }

    #[test]
    fn characters() {
        assert_eq!(parse_character("'a'"), Ok('a' as u32));
        assert_eq!(parse_character("'\\n'"), Ok('\n' as u32));
        assert_eq!(parse_character("'\\u0041'"), Ok(0x41));
        assert_eq!(parse_character("''"), Err(DiagnosticKind::EmptyCharacterLiteral));
        assert_eq!(parse_character("'ab'"), Err(DiagnosticKind::TooManyCharactersInCharacterLiteral));
        assert_eq!(parse_character("'\\q'"), Err(DiagnosticKind::IllegalEscape));
        assert_eq!(parse_character("'😀'"), Err(DiagnosticKind::TooManyCharactersInCharacterLiteral));
    }
}
