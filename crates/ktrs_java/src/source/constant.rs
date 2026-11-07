//! Java constant expressions (JLS 15.29): literal values (JLS 3.10), unary/binary/conditional
//! operators, casts to primitive types and `String`, with Java's numeric promotion, wrapping
//! integer arithmetic and string conversion. Written from the JLS; java-direct's
//! `ConstantEvaluator` approximates the same rules (see the crate docs for where results differ).
//!
//! Names are resolved by the caller through the `resolve_name` callback.

use crate::model::{JavaConstant, PrimitiveType};
use crate::syntax::ast::{BinaryOp, Expr, LiteralKind, TypeAst, UnaryOp};

/// `Err` is reserved for real failures (I/O, class files); `Ok(None)` means "not a constant".
/// Resolves a (possibly qualified) constant name to its value.
pub(crate) type NameResolver<'a, E> =
    dyn FnMut(&[ktrs_sema::name::Name]) -> Result<Option<JavaConstant>, E> + 'a;

pub(crate) fn evaluate<E>(
    text: &str,
    expr: &Expr,
    resolve_name: &mut NameResolver<'_, E>,
) -> Result<Option<JavaConstant>, E> {
    Ok(match expr {
        Expr::Literal { kind, span } => {
            literal(*kind, &text[span.start as usize..span.end as usize])
        }
        Expr::Name(parts) => {
            let names: Vec<_> = parts.iter().map(|p| p.name).collect();
            resolve_name(&names)?
        }
        Expr::Paren(e) => evaluate(text, e, resolve_name)?,
        Expr::Unary(op, e) => {
            // `-2147483648` / `-9223372036854775808L`: the literal is only valid under unary minus.
            if *op == UnaryOp::Minus {
                if let Expr::Literal {
                    kind: k @ (LiteralKind::Int | LiteralKind::Long),
                    span,
                } = &**e
                {
                    let t = &text[span.start as usize..span.end as usize];
                    if let Some(v) = negated_min_literal(*k, t) {
                        return Ok(Some(v));
                    }
                }
            }
            match evaluate(text, e, resolve_name)? {
                Some(v) => unary(*op, v),
                None => None,
            }
        }
        Expr::Binary { first, rest } => {
            let Some(mut acc) = evaluate(text, first, resolve_name)? else {
                return Ok(None);
            };
            for (op, rhs) in rest {
                let Some(r) = evaluate(text, rhs, resolve_name)? else {
                    return Ok(None);
                };
                match binary(*op, acc, r) {
                    Some(v) => acc = v,
                    None => return Ok(None),
                }
            }
            Some(acc)
        }
        Expr::Conditional(c, a, b) => {
            let Some(JavaConstant::Boolean(cond)) = evaluate(text, c, resolve_name)? else {
                return Ok(None);
            };
            let (Some(x), Some(y)) = (
                evaluate(text, a, resolve_name)?,
                evaluate(text, b, resolve_name)?,
            ) else {
                return Ok(None);
            };
            conditional(cond, x, y)
        }
        Expr::Cast(ty, e) => {
            let Some(v) = evaluate(text, e, resolve_name)? else {
                return Ok(None);
            };
            match ty {
                TypeAst::Primitive { ty: Some(p), .. } => cast(v, *p),
                TypeAst::Class { parts, .. }
                    if matches!(
                        parts
                            .iter()
                            .map(|p| p.name.name.as_str())
                            .collect::<Vec<_>>()
                            .as_slice(),
                        ["String"] | ["java", "lang", "String"]
                    ) && parts.iter().all(|p| p.type_arguments.is_none()) =>
                {
                    matches!(v, JavaConstant::String(_)).then_some(v)
                }
                _ => None,
            }
        }
        _ => None,
    })
}

fn negated_min_literal(kind: LiteralKind, text: &str) -> Option<JavaConstant> {
    let digits: String = text.chars().filter(|&c| c != '_').collect();
    match kind {
        LiteralKind::Int if digits == "2147483648" => Some(JavaConstant::Int(i32::MIN)),
        LiteralKind::Long if digits.trim_end_matches(['l', 'L']) == "9223372036854775808" => {
            Some(JavaConstant::Long(i64::MIN))
        }
        _ => None,
    }
}

// ------------------------------------------------------------------------------ literals

pub(crate) fn literal(kind: LiteralKind, text: &str) -> Option<JavaConstant> {
    match kind {
        LiteralKind::Int => integer_literal(text, false).and_then(|v| {
            Some(JavaConstant::Int(i32::try_from(v).ok().or_else(|| {
                // Non-decimal literals may use all 32 bits.
                (!is_decimal(text) && v <= u32::MAX as i128).then_some(v as u32 as i32)
            })?))
        }),
        LiteralKind::Long => integer_literal(text, true).and_then(|v| {
            Some(JavaConstant::Long(i64::try_from(v).ok().or_else(|| {
                (!is_decimal(text) && v <= u64::MAX as i128).then_some(v as u64 as i64)
            })?))
        }),
        LiteralKind::Float => float_literal(text).map(|v| JavaConstant::Float(v as f32)),
        LiteralKind::Double => float_literal(text).map(JavaConstant::Double),
        LiteralKind::Char => {
            let units = unescape(text.get(1..text.len().saturating_sub(1))?, false)?;
            match units.as_slice() {
                [u] => Some(JavaConstant::Char(*u)),
                _ => None,
            }
        }
        LiteralKind::String => {
            let units = unescape(text.get(1..text.len().saturating_sub(1))?, false)?;
            Some(JavaConstant::String(utf16_to_string(&units).into()))
        }
        LiteralKind::TextBlock => {
            let units = text_block(text)?;
            Some(JavaConstant::String(utf16_to_string(&units).into()))
        }
        LiteralKind::True => Some(JavaConstant::Boolean(true)),
        LiteralKind::False => Some(JavaConstant::Boolean(false)),
        LiteralKind::Null => None,
    }
}

fn is_decimal(text: &str) -> bool {
    let t = text.as_bytes();
    !(t.len() > 1
        && t[0] == b'0'
        && t[1..]
            .iter()
            .any(|c| c.is_ascii_alphanumeric() && *c != b'l' && *c != b'L'))
}

/// The unsigned magnitude of an integer literal (sign handled by unary minus).
fn integer_literal(text: &str, long: bool) -> Option<i128> {
    let mut t: String = text.chars().filter(|&c| c != '_').collect();
    if long {
        t.pop();
    }
    let (digits, radix) = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        (h, 16)
    } else if let Some(b) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        (b, 2)
    } else if t.len() > 1 && t.starts_with('0') {
        (&t[1..], 8)
    } else {
        (t.as_str(), 10)
    };
    if digits.is_empty() || digits.len() > 70 {
        return None;
    }
    i128::from_str_radix(digits, radix).ok()
}

fn float_literal(text: &str) -> Option<f64> {
    let mut t: String = text.chars().filter(|&c| c != '_').collect();
    if t.ends_with(['f', 'F', 'd', 'D']) {
        t.pop();
    }
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return hex_float(h);
    }
    t.parse::<f64>().ok()
}

/// `HexDigits [. HexDigits] p [+-] Digits`.
fn hex_float(t: &str) -> Option<f64> {
    let (mantissa, exp) = t.split_once(['p', 'P'])?;
    let exp: i32 = exp.parse().ok()?;
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    // Exact while the significant digits fit 64 bits (always for real-world literals).
    let mut mantissa: u64 = 0;
    let mut extra_exp = 0i32;
    for c in int.chars().chain(frac.chars()) {
        let d = c.to_digit(16)? as u64;
        if mantissa >> 60 == 0 {
            mantissa = mantissa * 16 + d;
        } else {
            extra_exp += 4;
        }
    }
    Some(scale_by_power_of_two(
        mantissa as f64,
        exp + extra_exp - 4 * frac.len() as i32,
    ))
}

/// `x * 2^e` without intermediate overflow/underflow (`Math.scalb`).
fn scale_by_power_of_two(mut x: f64, mut e: i32) -> f64 {
    while e > 1000 {
        x *= 2f64.powi(1000);
        e -= 1000;
    }
    while e < -1000 {
        x *= 2f64.powi(-1000);
        e += 1000;
    }
    x * 2f64.powi(e)
}

/// Escape sequences (JLS 3.10.7) into UTF-16 code units.
fn unescape(s: &str, in_text_block: bool) -> Option<Vec<u16>> {
    let mut out = Vec::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u16; 2];
            out.extend_from_slice(c.encode_utf16(&mut buf));
            continue;
        }
        let e = chars.next()?;
        let unit = match e {
            'b' => 8,
            't' => 9,
            'n' => 10,
            'f' => 12,
            'r' => 13,
            's' => 32,
            '"' => 34,
            '\'' => 39,
            '\\' => 92,
            // Only lone surrogates reach here (see `translate_unicode_escapes`).
            'u' => {
                while chars.peek() == Some(&'u') {
                    chars.next();
                }
                let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                u16::from_str_radix(&hex, 16).ok()?
            }
            '\n' if in_text_block => continue,
            '\r' if in_text_block => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                continue;
            }
            '0'..='7' => {
                let mut v = e.to_digit(8)?;
                let max_digits = if e <= '3' { 3 } else { 2 };
                for _ in 1..max_digits {
                    match chars.peek().and_then(|c| c.to_digit(8)) {
                        Some(d) => {
                            v = v * 8 + d;
                            chars.next();
                        }
                        None => break,
                    }
                }
                v as u16
            }
            _ => return None,
        };
        out.push(unit);
    }
    Some(out)
}

/// JLS 3.10.6: strip incidental indentation and trailing spaces, then interpret escapes.
fn text_block(text: &str) -> Option<Vec<u16>> {
    let inner = text.strip_prefix("\"\"\"")?.strip_suffix("\"\"\"")?;
    // Content starts after the line terminator following the opening delimiter.
    let content = &inner[inner.find(['\n', '\r'])?..];
    let content = content
        .strip_prefix("\r\n")
        .or_else(|| content.strip_prefix('\n'))
        .or_else(|| content.strip_prefix('\r'))?;
    let lines: Vec<&str> = content
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let is_blank = |l: &str| l.chars().all(|c| c == ' ' || c == '\t' || c == '\u{c}');
    let last_is_closing = lines.last().is_some_and(|l| is_blank(l));
    let indent = |l: &str| l.chars().take_while(|c| c.is_whitespace()).count();
    let min_indent = lines
        .iter()
        .enumerate()
        .filter(|(i, l)| !is_blank(l) || (*i == lines.len() - 1 && last_is_closing))
        .map(|(_, l)| indent(l))
        .min()
        .unwrap_or(0);
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        let stripped: String = if is_blank(l) {
            String::new()
        } else {
            l.chars().skip(min_indent).collect()
        };
        let stripped = stripped.trim_end_matches([' ', '\t', '\u{c}']);
        out.push_str(stripped);
        if i + 1 < lines.len() {
            out.push('\n');
        }
    }
    unescape(&out, true)
}

pub(crate) fn utf16_to_string(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied())
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

// ------------------------------------------------------------------------------ operators

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Num {
    Int,
    Long,
    Float,
    Double,
}

fn numeric_kind(v: &JavaConstant) -> Option<Num> {
    Some(match v {
        JavaConstant::Byte(_)
        | JavaConstant::Short(_)
        | JavaConstant::Char(_)
        | JavaConstant::Int(_) => Num::Int,
        JavaConstant::Long(_) => Num::Long,
        JavaConstant::Float(_) => Num::Float,
        JavaConstant::Double(_) => Num::Double,
        _ => return None,
    })
}

fn as_i64(v: &JavaConstant) -> i64 {
    match *v {
        JavaConstant::Byte(x) => x as i64,
        JavaConstant::Short(x) => x as i64,
        JavaConstant::Char(x) => x as i64,
        JavaConstant::Int(x) => x as i64,
        JavaConstant::Long(x) => x,
        JavaConstant::Float(x) => x as i64,
        JavaConstant::Double(x) => x as i64,
        _ => 0,
    }
}

fn as_f64(v: &JavaConstant) -> f64 {
    match *v {
        JavaConstant::Float(x) => x as f64,
        JavaConstant::Double(x) => x,
        _ => as_i64(v) as f64,
    }
}

fn unary(op: UnaryOp, v: JavaConstant) -> Option<JavaConstant> {
    if op == UnaryOp::Not {
        return match v {
            JavaConstant::Boolean(b) => Some(JavaConstant::Boolean(!b)),
            _ => None,
        };
    }
    let k = numeric_kind(&v)?;
    Some(match (op, k) {
        (UnaryOp::Plus, _) => promote(v, k),
        (UnaryOp::Minus, Num::Int) => JavaConstant::Int((as_i64(&v) as i32).wrapping_neg()),
        (UnaryOp::Minus, Num::Long) => JavaConstant::Long(as_i64(&v).wrapping_neg()),
        (UnaryOp::Minus, Num::Float) => JavaConstant::Float(-(as_f64(&v) as f32)),
        (UnaryOp::Minus, Num::Double) => JavaConstant::Double(-as_f64(&v)),
        (UnaryOp::BitNot, Num::Int) => JavaConstant::Int(!(as_i64(&v) as i32)),
        (UnaryOp::BitNot, Num::Long) => JavaConstant::Long(!as_i64(&v)),
        _ => return None,
    })
}

fn promote(v: JavaConstant, k: Num) -> JavaConstant {
    match k {
        Num::Int => JavaConstant::Int(as_i64(&v) as i32),
        Num::Long => JavaConstant::Long(as_i64(&v)),
        Num::Float => JavaConstant::Float(as_f64(&v) as f32),
        Num::Double => JavaConstant::Double(as_f64(&v)),
    }
}

fn binary(op: BinaryOp, l: JavaConstant, r: JavaConstant) -> Option<JavaConstant> {
    use BinaryOp::*;
    if op == Add && (matches!(l, JavaConstant::String(_)) || matches!(r, JavaConstant::String(_))) {
        return Some(JavaConstant::String(
            format!("{}{}", to_java_string(&l), to_java_string(&r)).into(),
        ));
    }
    if let (JavaConstant::Boolean(a), JavaConstant::Boolean(b)) = (&l, &r) {
        let (a, b) = (*a, *b);
        return Some(JavaConstant::Boolean(match op {
            And | BitAnd => a & b,
            Or | BitOr => a | b,
            BitXor | Ne => a ^ b,
            Eq => a == b,
            _ => return None,
        }));
    }
    let (lk, rk) = (numeric_kind(&l)?, numeric_kind(&r)?);
    if matches!(op, Shl | Shr | UShr) {
        // Unary promotion of each operand separately; the result has the left operand's type.
        let shift = as_i64(&r);
        return Some(match lk {
            Num::Int => {
                let a = as_i64(&l) as i32;
                let s = (shift & 31) as u32;
                JavaConstant::Int(match op {
                    Shl => a.wrapping_shl(s),
                    Shr => a >> s,
                    _ => ((a as u32) >> s) as i32,
                })
            }
            Num::Long => {
                let a = as_i64(&l);
                let s = (shift & 63) as u32;
                JavaConstant::Long(match op {
                    Shl => a.wrapping_shl(s),
                    Shr => a >> s,
                    _ => ((a as u64) >> s) as i64,
                })
            }
            _ => return None,
        });
    }
    let k = lk.max(rk);
    let cmp = |o: std::cmp::Ordering| -> bool {
        match op {
            Lt => o.is_lt(),
            Gt => o.is_gt(),
            Le => o.is_le(),
            Ge => o.is_ge(),
            Eq => o.is_eq(),
            _ => o.is_ne(),
        }
    };
    match k {
        Num::Int | Num::Long => {
            let (a, b) = (as_i64(&l), as_i64(&r));
            if matches!(op, Lt | Gt | Le | Ge | Eq | Ne) {
                return Some(JavaConstant::Boolean(cmp(a.cmp(&b))));
            }
            let v = if k == Num::Int {
                let (a, b) = (a as i32, b as i32);
                JavaConstant::Int(match op {
                    Mul => a.wrapping_mul(b),
                    Div => a
                        .checked_div(b)
                        .or_else(|| (b == -1).then_some(a.wrapping_neg()))?,
                    Rem => {
                        if b == 0 {
                            return None;
                        }
                        a.wrapping_rem(b)
                    }
                    Add => a.wrapping_add(b),
                    Sub => a.wrapping_sub(b),
                    BitAnd => a & b,
                    BitOr => a | b,
                    BitXor => a ^ b,
                    _ => return None,
                })
            } else {
                JavaConstant::Long(match op {
                    Mul => a.wrapping_mul(b),
                    Div => a
                        .checked_div(b)
                        .or_else(|| (b == -1).then_some(a.wrapping_neg()))?,
                    Rem => {
                        if b == 0 {
                            return None;
                        }
                        a.wrapping_rem(b)
                    }
                    Add => a.wrapping_add(b),
                    Sub => a.wrapping_sub(b),
                    BitAnd => a & b,
                    BitOr => a | b,
                    BitXor => a ^ b,
                    _ => return None,
                })
            };
            Some(v)
        }
        Num::Float | Num::Double => {
            let (a, b) = if k == Num::Float {
                ((as_f64(&l) as f32) as f64, (as_f64(&r) as f32) as f64)
            } else {
                (as_f64(&l), as_f64(&r))
            };
            if matches!(op, Lt | Gt | Le | Ge | Eq | Ne) {
                let res = match op {
                    Lt => a < b,
                    Gt => a > b,
                    Le => a <= b,
                    Ge => a >= b,
                    Eq => a == b,
                    _ => a != b,
                };
                return Some(JavaConstant::Boolean(res));
            }
            if k == Num::Float {
                let (a, b) = (a as f32, b as f32);
                Some(JavaConstant::Float(match op {
                    Mul => a * b,
                    Div => a / b,
                    Rem => a % b,
                    Add => a + b,
                    Sub => a - b,
                    _ => return None,
                }))
            } else {
                Some(JavaConstant::Double(match op {
                    Mul => a * b,
                    Div => a / b,
                    Rem => a % b,
                    Add => a + b,
                    Sub => a - b,
                    _ => return None,
                }))
            }
        }
    }
}

/// JLS 15.25 for constant operands.
fn conditional(cond: bool, a: JavaConstant, b: JavaConstant) -> Option<JavaConstant> {
    let pick = if cond { a.clone() } else { b.clone() };
    match (&a, &b) {
        (JavaConstant::Boolean(_), JavaConstant::Boolean(_))
        | (JavaConstant::String(_), JavaConstant::String(_)) => Some(pick),
        _ => {
            numeric_kind(&a)?;
            numeric_kind(&b)?;
            cast(pick, conditional_numeric_type(&a, &b))
        }
    }
}

fn primitive_of(v: &JavaConstant) -> Option<PrimitiveType> {
    Some(match v {
        JavaConstant::Boolean(_) => PrimitiveType::Boolean,
        JavaConstant::Char(_) => PrimitiveType::Char,
        JavaConstant::Byte(_) => PrimitiveType::Byte,
        JavaConstant::Short(_) => PrimitiveType::Short,
        JavaConstant::Int(_) => PrimitiveType::Int,
        JavaConstant::Long(_) => PrimitiveType::Long,
        JavaConstant::Float(_) => PrimitiveType::Float,
        JavaConstant::Double(_) => PrimitiveType::Double,
        JavaConstant::String(_) => return None,
    })
}

fn conditional_numeric_type(a: &JavaConstant, b: &JavaConstant) -> PrimitiveType {
    use PrimitiveType::*;
    let (ta, tb) = (
        primitive_of(a).unwrap_or(Int),
        primitive_of(b).unwrap_or(Int),
    );
    if ta == tb {
        return ta;
    }
    let fits = |v: &JavaConstant, t: PrimitiveType| -> bool {
        let JavaConstant::Int(x) = *v else {
            return false;
        };
        match t {
            Byte => i8::try_from(x).is_ok(),
            Short => i16::try_from(x).is_ok(),
            Char => u16::try_from(x).is_ok(),
            _ => false,
        }
    };
    match (ta, tb) {
        (Byte, Short) | (Short, Byte) => Short,
        (t @ (Byte | Short | Char), Int) if fits(b, t) => t,
        (Int, t @ (Byte | Short | Char)) if fits(a, t) => t,
        _ => {
            let k = numeric_kind(a)
                .unwrap_or(Num::Int)
                .max(numeric_kind(b).unwrap_or(Num::Int));
            match k {
                Num::Int => Int,
                Num::Long => Long,
                Num::Float => Float,
                Num::Double => Double,
            }
        }
    }
}

/// Casting conversion to a primitive type (JLS 5.5) for a constant.
pub(crate) fn cast(v: JavaConstant, to: PrimitiveType) -> Option<JavaConstant> {
    if to == PrimitiveType::Boolean || matches!(v, JavaConstant::Boolean(_)) {
        return (to == PrimitiveType::Boolean && matches!(v, JavaConstant::Boolean(_)))
            .then_some(v);
    }
    numeric_kind(&v)?;
    let is_float = matches!(v, JavaConstant::Float(_) | JavaConstant::Double(_));
    // Floating to integral narrowing goes through int (or long) first (JLS 5.1.3).
    let as_int = || {
        if is_float {
            as_f64(&v) as i32
        } else {
            as_i64(&v) as i32
        }
    };
    Some(match to {
        PrimitiveType::Byte => JavaConstant::Byte(as_int() as i8),
        PrimitiveType::Short => JavaConstant::Short(as_int() as i16),
        PrimitiveType::Char => JavaConstant::Char(as_int() as u16),
        PrimitiveType::Int => JavaConstant::Int(as_int()),
        PrimitiveType::Long => JavaConstant::Long(if is_float {
            as_f64(&v) as i64
        } else {
            as_i64(&v)
        }),
        PrimitiveType::Float => JavaConstant::Float(match v {
            JavaConstant::Long(x) => x as f32,
            JavaConstant::Double(x) => x as f32,
            _ => as_f64(&v) as f32,
        }),
        PrimitiveType::Double => JavaConstant::Double(as_f64(&v)),
        PrimitiveType::Boolean => unreachable!(),
    })
}

/// Assignment conversion of a constant to a field type (JLS 5.2): widening, or narrowing of an
/// `int`-ish constant to `byte`/`short`/`char` when representable.
pub(crate) fn coerce_to_field_type(
    v: JavaConstant,
    to: Option<PrimitiveType>,
) -> Option<JavaConstant> {
    match to {
        None => matches!(v, JavaConstant::String(_)).then_some(v),
        Some(PrimitiveType::Boolean) => matches!(v, JavaConstant::Boolean(_)).then_some(v),
        Some(p) => {
            let from = primitive_of(&v)?;
            if from == PrimitiveType::Boolean {
                return None;
            }
            let widening = match (from, p) {
                (a, b) if a == b => true,
                (PrimitiveType::Byte, PrimitiveType::Short) => true,
                (
                    PrimitiveType::Byte | PrimitiveType::Short | PrimitiveType::Char,
                    PrimitiveType::Int
                    | PrimitiveType::Long
                    | PrimitiveType::Float
                    | PrimitiveType::Double,
                ) => true,
                (
                    PrimitiveType::Int,
                    PrimitiveType::Long | PrimitiveType::Float | PrimitiveType::Double,
                ) => true,
                (PrimitiveType::Long, PrimitiveType::Float | PrimitiveType::Double) => true,
                (PrimitiveType::Float, PrimitiveType::Double) => true,
                _ => false,
            };
            let narrowing_constant = matches!(
                from,
                PrimitiveType::Byte
                    | PrimitiveType::Short
                    | PrimitiveType::Char
                    | PrimitiveType::Int
            ) && matches!(
                p,
                PrimitiveType::Byte | PrimitiveType::Short | PrimitiveType::Char
            ) && {
                let x = as_i64(&v);
                match p {
                    PrimitiveType::Byte => i8::try_from(x).is_ok(),
                    PrimitiveType::Short => i16::try_from(x).is_ok(),
                    _ => u16::try_from(x).is_ok(),
                }
            };
            (widening || narrowing_constant)
                .then(|| cast(v, p))
                .flatten()
        }
    }
}

/// String conversion (JLS 5.1.11) of a constant.
pub(crate) fn to_java_string(v: &JavaConstant) -> String {
    match v {
        JavaConstant::Boolean(b) => b.to_string(),
        JavaConstant::Char(c) => utf16_to_string(&[*c]),
        JavaConstant::Byte(x) => x.to_string(),
        JavaConstant::Short(x) => x.to_string(),
        JavaConstant::Int(x) => x.to_string(),
        JavaConstant::Long(x) => x.to_string(),
        JavaConstant::Float(x) => java_float_to_string(*x as f64, format!("{:e}", x)),
        JavaConstant::Double(x) => java_float_to_string(*x, format!("{:e}", x)),
        JavaConstant::String(s) => s.to_string(),
    }
}

/// `Double.toString` / `Float.toString` (shortest repr, JDK 19+) given Rust's shortest `{:e}`.
fn java_float_to_string(x: f64, sci: String) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0.0".into()
        } else {
            "0.0".into()
        };
    }
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    if (-3..7).contains(&exp) {
        if exp >= 0 {
            let int_len = exp as usize + 1;
            let padded = format!("{digits:0<int_len$}");
            out.push_str(&padded[..int_len]);
            out.push('.');
            let frac = &padded[int_len..];
            out.push_str(if frac.is_empty() { "0" } else { frac });
        } else {
            out.push_str("0.");
            out.push_str(&"0".repeat((-exp - 1) as usize));
            out.push_str(&digits);
        }
    } else {
        out.push_str(&digits[..1]);
        out.push('.');
        out.push_str(if digits.len() > 1 { &digits[1..] } else { "0" });
        out.push('E');
        out.push_str(&exp.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_src(src: &str) -> Option<JavaConstant> {
        let text = format!("class A {{ Object x = {src}; }}");
        let unit = crate::syntax::parse_compilation_unit(&text);
        assert!(unit.errors.is_empty(), "{:?}", unit.errors);
        let crate::syntax::ast::Member::Field(f) = &unit.types[0].members[0] else {
            panic!()
        };
        evaluate::<()>(&text, f.initializer.as_ref().unwrap(), &mut |_| Ok(None)).unwrap()
    }

    #[test]
    fn folding() {
        use JavaConstant::*;
        assert_eq!(eval_src("1 + 2 * 3"), Some(Int(7)));
        assert_eq!(eval_src("-2147483648"), Some(Int(i32::MIN)));
        assert_eq!(eval_src("0xFFFFFFFF"), Some(Int(-1)));
        assert_eq!(eval_src("2147483648"), None);
        assert_eq!(eval_src("Integer.MAX_VALUE"), None);
        assert_eq!(eval_src("1 << 33"), Some(Int(2)));
        assert_eq!(eval_src("-1 >>> 28"), Some(Int(15)));
        assert_eq!(eval_src("1L << 33"), Some(Long(1 << 33)));
        assert_eq!(eval_src("1 / 0"), None);
        assert_eq!(eval_src("1.0 / 0"), Some(Double(f64::INFINITY)));
        assert_eq!(eval_src("'a' + 1"), Some(Int(98)));
        assert_eq!(eval_src("(char) ('a' + 1)"), Some(Char(98)));
        assert_eq!(eval_src("\"a\" + 1 + 2"), Some(String("a12".into())));
        assert_eq!(eval_src("1 + 2 + \"a\""), Some(String("3a".into())));
        assert_eq!(
            eval_src("\"x\" + 1.0 + 'c' + true + 1e10 + 0.001f + 1.0E-5"),
            Some(String("x1.0ctrue1.0E100.0011.0E-5".into()))
        );
        assert_eq!(eval_src("(byte) 200"), Some(Byte(-56)));
        assert_eq!(eval_src("(int) 3.9e10"), Some(Int(i32::MAX)));
        assert_eq!(eval_src("true ? 1 : 2L"), Some(Long(1)));
        assert_eq!(eval_src("!(1 < 2) || 3 >= 3"), Some(Boolean(true)));
        assert_eq!(eval_src("0x1p4"), Some(Double(16.0)));
        assert_eq!(eval_src("0x1.0p-1022"), Some(Double(f64::MIN_POSITIVE)));
        assert_eq!(
            eval_src("0x0.0000000000001P-1022"),
            Some(Double(f64::from_bits(1)))
        );
        assert_eq!(eval_src("0x1.fffffeP+127f"), Some(Float(f32::MAX)));
        assert_eq!(eval_src("'\\u0041'"), Some(Char(65)));
        assert_eq!(eval_src("\"\\t\\101\\0\""), Some(String("\tA\0".into())));
        assert_eq!(
            eval_src("\"\"\"\n    a\n      b\\s\n    \"\"\""),
            Some(String("a\n  b \n".into()))
        );
        assert_eq!(eval_src("(String) \"s\""), Some(String("s".into())));
        assert_eq!(eval_src("null"), None);
        assert_eq!(eval_src("1_000_000"), Some(Int(1_000_000)));
        assert_eq!(eval_src("077"), Some(Int(63)));
        assert_eq!(eval_src("100.0f / 3"), Some(Float(100.0f32 / 3.0)));
    }

    #[test]
    fn coercion() {
        assert_eq!(
            coerce_to_field_type(JavaConstant::Int(100), Some(PrimitiveType::Long)),
            Some(JavaConstant::Long(100))
        );
        assert_eq!(
            coerce_to_field_type(JavaConstant::Int(1), Some(PrimitiveType::Byte)),
            Some(JavaConstant::Byte(1))
        );
        assert_eq!(
            coerce_to_field_type(JavaConstant::Int(1000), Some(PrimitiveType::Byte)),
            None
        );
        assert_eq!(
            coerce_to_field_type(JavaConstant::Int(65), Some(PrimitiveType::Char)),
            Some(JavaConstant::Char(65))
        );
        assert_eq!(
            coerce_to_field_type(JavaConstant::Long(1), Some(PrimitiveType::Int)),
            None
        );
    }
}
