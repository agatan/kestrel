//! Kotlin lexer.
//!
//! Hand-written port of `compiler/psi/parser/src/org/jetbrains/kotlin/lexer/Kotlin.flex`
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming
//! Language contributors, Apache License 2.0). Modified: translated from JFlex to Rust.
//!
//! The token stream is identical to the JFlex lexer's, including zero-length
//! `DANGLING_NEWLINE` tokens. Carriage returns are additionally treated as white space
//! so that CRLF sources (which kotlinc normalizes before lexing) lex the same way.

use crate::kind::SyntaxKind::{self, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: SyntaxKind,
    pub start: u32,
}

/// Lexed file: kinds and start offsets in parallel arrays, plus a sentinel end offset.
#[derive(Clone, Debug, Default)]
pub struct Tokens {
    pub kinds: Vec<SyntaxKind>,
    /// `starts[i]` is the start offset of token `i`; `starts[len]` is the text length.
    pub starts: Vec<u32>,
}

impl Tokens {
    #[inline]
    pub fn len(&self) -> usize {
        self.kinds.len()
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }
    #[inline]
    pub fn range(&self, i: usize) -> (u32, u32) {
        (self.starts[i], self.starts[i + 1])
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Initial,
    StringPrefix,
    String,
    RawString,
    ShortTemplateEntry,
    LongTemplateEntry,
    UnmatchedBacktick,
}

#[derive(Clone, Copy)]
pub(crate) struct Saved {
    state: State,
    lbrace_count: u32,
    required_prefix: i32,
}

struct Lexer<'a, 'o> {
    src: &'a [u8],
    text: &'a str,
    pos: usize,
    state: State,
    stack: &'o mut Vec<Saved>,
    lbrace_count: u32,
    required_prefix: i32,
    out: &'o mut Tokens,
}

pub fn tokenize(text: &str) -> Tokens {
    let mut out = Tokens::default();
    tokenize_into(text, &mut out, &mut Vec::new());
    out
}

/// [`tokenize`] into `out` (cleared first), reusing its buffers and the state stack `stack`.
pub(crate) fn tokenize_into(text: &str, out: &mut Tokens, stack: &mut Vec<Saved>) {
    out.kinds.clear();
    out.starts.clear();
    stack.clear();
    out.kinds.reserve(text.len() / 3);
    out.starts.reserve(text.len() / 3 + 1);
    let mut lx = Lexer { src: text.as_bytes(), text, pos: 0, state: State::Initial, stack, lbrace_count: 0, required_prefix: -1, out };
    lx.run();
    lx.out.starts.push(text.len() as u32);
}

#[inline]
fn is_letter(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}
#[inline]
fn is_ident_part(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}
#[inline]
fn is_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

fn hard_keyword(s: &[u8]) -> Option<SyntaxKind> {
    Some(match s {
        b"typealias" => TYPE_ALIAS_KEYWORD,
        b"interface" => INTERFACE_KEYWORD,
        b"continue" => CONTINUE_KEYWORD,
        b"package" => PACKAGE_KEYWORD,
        b"return" => RETURN_KEYWORD,
        b"object" => OBJECT_KEYWORD,
        b"while" => WHILE_KEYWORD,
        b"break" => BREAK_KEYWORD,
        b"class" => CLASS_KEYWORD,
        b"throw" => THROW_KEYWORD,
        b"false" => FALSE_KEYWORD,
        b"super" => SUPER_KEYWORD,
        b"typeof" => TYPEOF_KEYWORD,
        b"when" => WHEN_KEYWORD,
        b"true" => TRUE_KEYWORD,
        b"this" => THIS_KEYWORD,
        b"null" => NULL_KEYWORD,
        b"else" => ELSE_KEYWORD,
        b"try" => TRY_KEYWORD,
        b"val" => VAL_KEYWORD,
        b"var" => VAR_KEYWORD,
        b"fun" => FUN_KEYWORD,
        b"for" => FOR_KEYWORD,
        b"is" => IS_KEYWORD,
        b"in" => IN_KEYWORD,
        b"if" => IF_KEYWORD,
        b"do" => DO_KEYWORD,
        b"as" => AS_KEYWORD,
        _ => return None,
    })
}

impl Lexer<'_, '_> {
    #[inline]
    fn peek(&self, off: usize) -> u8 {
        *self.src.get(self.pos + off).unwrap_or(&0)
    }
    #[inline]
    fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }
    #[inline]
    fn char_at(&self, pos: usize) -> Option<char> {
        let b = *self.src.get(pos)?;
        if b < 0x80 {
            Some(b as char)
        } else {
            self.text[pos..].chars().next()
        }
    }
    #[inline]
    fn emit(&mut self, kind: SyntaxKind, start: usize) {
        self.out.kinds.push(kind);
        self.out.starts.push(start as u32);
    }

    fn push_state(&mut self, st: State) {
        self.stack.push(Saved { state: self.state, lbrace_count: self.lbrace_count, required_prefix: self.required_prefix });
        self.lbrace_count = 0;
        self.required_prefix = -1;
        self.state = st;
    }
    fn push_interpolation_prefix(&mut self, prefix: i32) {
        self.stack.push(Saved { state: self.state, lbrace_count: self.lbrace_count, required_prefix: self.required_prefix });
        self.lbrace_count = 0;
        self.required_prefix = prefix;
        self.state = State::StringPrefix;
    }
    fn pop_state(&mut self) {
        // JFlex would throw on an empty stack; that cannot happen for the rules below.
        let s = self.stack.pop().expect("lexer state stack underflow");
        self.lbrace_count = s.lbrace_count;
        self.required_prefix = s.required_prefix;
        self.state = s.state;
    }

    /// Length of a (plain or escaped) identifier at `pos`, or 0.
    fn ident_len_at(&self, pos: usize) -> usize {
        let Some(c) = self.char_at(pos) else { return 0 };
        if c == '`' {
            let mut p = pos + 1;
            while p < self.src.len() {
                let b = self.src[p];
                if b == b'`' {
                    return if p > pos + 1 { p + 1 - pos } else { 0 };
                }
                if b == b'\n' {
                    return 0;
                }
                p += 1;
            }
            return 0;
        }
        if !is_letter(c) {
            return 0;
        }
        let mut p = pos + c.len_utf8();
        while let Some(c) = self.char_at(p) {
            if !is_ident_part(c) {
                break;
            }
            p += c.len_utf8();
        }
        p - pos
    }

    fn run(&mut self) {
        while !self.at_end() {
            match self.state {
                State::Initial | State::LongTemplateEntry | State::UnmatchedBacktick => self.lex_main(),
                State::StringPrefix => self.lex_string_prefix(),
                State::String | State::RawString => self.lex_string(),
                State::ShortTemplateEntry => self.lex_short_template(),
            }
        }
    }

    fn lex_string_prefix(&mut self) {
        let start = self.pos;
        if self.src[self.pos..].starts_with(b"\"\"\"") {
            self.pos += 3;
            self.state = State::RawString;
        } else if self.peek(0) == b'"' {
            self.pos += 1;
            self.state = State::String;
        } else {
            // Unreachable for well-formed input: we only enter STRING_PREFIX before a quote.
            self.bad_char_exclusive();
            return;
        }
        self.emit(OPEN_QUOTE, start);
    }

    /// `<exclusive> .` fallback (any char except newline), or `[\s\S]` semantics for '\n'.
    fn bad_char_exclusive(&mut self) {
        let start = self.pos;
        let c = self.char_at(self.pos).unwrap();
        self.pos += c.len_utf8();
        self.emit(BAD_CHARACTER, start);
    }

    fn lex_string(&mut self) {
        let start = self.pos;
        let raw = self.state == State::RawString;
        let b = self.peek(0);
        match b {
            b'\n' if raw => {
                self.pos += 1;
                self.emit(REGULAR_STRING_PART, start);
            }
            b'\n' => {
                // popState(); yypushback(1); -> zero length token
                self.pop_state();
                self.emit(DANGLING_NEWLINE, start);
            }
            b'"' if raw => {
                let mut n = 0;
                while self.peek(n) == b'"' {
                    n += 1;
                }
                if n >= 3 {
                    if n == 3 {
                        self.pos += 3;
                        self.pop_state();
                        self.emit(CLOSING_QUOTE, start);
                    } else {
                        self.pos += n - 3;
                        self.emit(REGULAR_STRING_PART, start);
                    }
                } else {
                    self.pos += 1;
                    self.emit(REGULAR_STRING_PART, start);
                }
            }
            b'"' => {
                self.pos += 1;
                self.pop_state();
                self.emit(CLOSING_QUOTE, start);
            }
            b'\\' if raw => {
                self.pos += 1;
                self.emit(REGULAR_STRING_PART, start);
            }
            b'\\' => {
                let len = self.escape_len(self.pos);
                if len == 0 {
                    self.bad_char_exclusive();
                } else {
                    self.pos += len;
                    self.emit(ESCAPE_SEQUENCE, start);
                }
            }
            b'$' => self.lex_dollar_in_string(),
            _ => {
                let mut p = self.pos;
                while p < self.src.len() && !matches!(self.src[p], b'\\' | b'"' | b'\n' | b'$') {
                    p += 1;
                }
                self.pos = p;
                self.emit(REGULAR_STRING_PART, start);
            }
        }
    }

    /// Length of `ESCAPE_SEQUENCE` at `pos` (which holds a backslash), or 0.
    fn escape_len(&self, pos: usize) -> usize {
        let s = &self.src[pos..];
        if s.len() >= 6 && s[1] == b'u' && s[2..6].iter().all(|&b| is_hex(b)) {
            return 6;
        }
        match self.char_at(pos + 1) {
            Some('\n') | None => 0,
            Some(c) => 1 + c.len_utf8(),
        }
    }

    fn lex_dollar_in_string(&mut self) {
        let start = self.pos;
        let mut d = 0;
        while self.peek(d) == b'$' {
            d += 1;
        }
        let ident = self.ident_len_at(self.pos + d);
        let lbrace = self.peek(d) == b'{';
        let p = self.required_prefix;
        let di = d as i32;
        if ident > 0 {
            // SHORT_TEMPLATE_ENTRY
            if di == p {
                self.pos += d;
                self.push_state(State::ShortTemplateEntry);
                self.emit(SHORT_TEMPLATE_ENTRY_START, start);
            } else if di < p {
                self.pos += d;
                self.emit(REGULAR_STRING_PART, start);
            } else {
                self.pos += (di - p) as usize;
                self.emit(REGULAR_STRING_PART, start);
            }
        } else if lbrace {
            // LONG_TEMPLATE_ENTRY_START
            if di == p {
                self.pos += d + 1;
                self.push_state(State::LongTemplateEntry);
                self.emit(LONG_TEMPLATE_ENTRY_START, start);
            } else if di < p {
                self.pos += d;
                self.emit(REGULAR_STRING_PART, start);
            } else {
                self.pos += (di - p) as usize;
                self.emit(REGULAR_STRING_PART, start);
            }
        } else {
            // LONELY_DOLLAR
            self.pos += d;
            self.emit(REGULAR_STRING_PART, start);
        }
    }

    fn lex_short_template(&mut self) {
        let start = self.pos;
        let n = self.ident_len_at(self.pos);
        if n > 0 {
            let kind = if &self.src[self.pos..self.pos + n] == b"this" { THIS_KEYWORD } else { IDENTIFIER };
            self.pos += n;
            self.pop_state();
            self.emit(kind, start);
        } else if self.peek(0) == b'\n' {
            // `[\s\S]` main fallback does not apply to exclusive states; '\n' is not matched by
            // `.` in JFlex, so JFlex would error. Emit a bad character to stay total.
            self.pos += 1;
            self.emit(BAD_CHARACTER, start);
        } else {
            self.bad_char_exclusive();
        }
    }

    /// Block or doc comment beginning at `self.pos` (pointing at `/*`).
    fn lex_block_comment(&mut self, kind: SyntaxKind, open_len: usize) {
        let start = self.pos;
        self.pos += open_len;
        let mut depth = 0u32;
        loop {
            if self.at_end() {
                break;
            }
            let b = self.src[self.pos];
            if b == b'/' && self.peek(1) == b'*' {
                depth += 1;
                self.pos += 2;
            } else if b == b'*' && self.peek(1) == b'/' {
                self.pos += 2;
                if depth > 0 {
                    depth -= 1;
                } else {
                    break;
                }
            } else {
                self.pos += 1;
            }
        }
        self.emit(kind, start);
    }

    fn lex_number(&mut self) -> SyntaxKind {
        // Longest match between INTEGER_LITERAL (+ `..` lookahead) and DOUBLE_LITERAL.
        let s = self.src;
        let start = self.pos;
        let digits = |mut p: usize| -> usize {
            // DIGITS = [0-9][_0-9]* ; returns end
            if p < s.len() && s[p].is_ascii_digit() {
                p += 1;
                while p < s.len() && (s[p].is_ascii_digit() || s[p] == b'_') {
                    p += 1;
                }
            }
            p
        };
        let int_suffix = |mut p: usize| -> usize {
            if p < s.len() && (s[p] == b'u' || s[p] == b'U') {
                p += 1;
            }
            if p < s.len() && (s[p] == b'l' || s[p] == b'L') {
                p += 1;
            }
            p
        };
        let exponent = |p: usize| -> Option<usize> {
            if p < s.len() && (s[p] == b'e' || s[p] == b'E') {
                let mut q = p + 1;
                if q < s.len() && (s[q] == b'+' || s[q] == b'-') {
                    q += 1;
                }
                while q < s.len() && (s[q].is_ascii_digit() || s[q] == b'_') {
                    q += 1;
                }
                Some(q)
            } else {
                None
            }
        };
        let f_suffix = |p: usize| -> usize {
            if p < s.len() && (s[p] == b'f' || s[p] == b'F') {
                p + 1
            } else {
                p
            }
        };

        // integer
        let mut int_end = 0;
        if s[start].is_ascii_digit() {
            if s[start] == b'0' && start + 1 < s.len() && (s[start + 1] == b'x' || s[start + 1] == b'X') {
                let mut p = start + 2;
                while p < s.len() && (is_hex(s[p]) || s[p] == b'_') {
                    p += 1;
                }
                int_end = int_suffix(p);
            } else if s[start] == b'0' && start + 1 < s.len() && (s[start + 1] == b'b' || s[start + 1] == b'B') {
                let mut p = start + 2;
                while p < s.len() && (s[p].is_ascii_digit() || s[p] == b'_') {
                    p += 1;
                }
                int_end = int_suffix(p);
            }
            let dec = int_suffix(digits(start));
            int_end = int_end.max(dec);
        }

        // double
        let mut dbl_end = 0;
        {
            // DIGITS? "." DIGITS EXPONENT? [Ff]?
            let p = digits(start);
            if p < s.len() && s[p] == b'.' && p + 1 < s.len() && s[p + 1].is_ascii_digit() {
                let q = digits(p + 1);
                let q = exponent(q).unwrap_or(q);
                dbl_end = f_suffix(q);
            }
            // DIGITS (EXPONENT [Ff]? | [Ff])
            if p > start {
                if let Some(q) = exponent(p) {
                    dbl_end = dbl_end.max(f_suffix(q));
                } else if p < s.len() && (s[p] == b'f' || s[p] == b'F') {
                    dbl_end = dbl_end.max(p + 1);
                }
            }
        }
        // `{INTEGER_LITERAL}\.\.` has length int_end + 2 and wins over a double of the same or
        // shorter length; it yields INTEGER_LITERAL of length int_end.
        let int_range = int_end > 0 && s.get(int_end) == Some(&b'.') && s.get(int_end + 1) == Some(&b'.');
        if dbl_end > int_end && !(int_range && int_end + 2 >= dbl_end) {
            self.pos = dbl_end;
            FLOAT_LITERAL
        } else {
            self.pos = int_end;
            INTEGER_LITERAL
        }
    }

    fn lex_char_literal(&mut self) {
        let s = self.src;
        let mut p = self.pos + 1;
        loop {
            if p >= s.len() {
                break;
            }
            match s[p] {
                b'\'' => {
                    p += 1;
                    break;
                }
                b'\n' => break,
                b'\\' => {
                    let len = self.escape_len(p);
                    if len == 0 {
                        // trailing `\` alternative
                        p += 1;
                        break;
                    }
                    p += len;
                }
                _ => {
                    p += self.char_at(p).unwrap().len_utf8();
                }
            }
        }
        self.pos = p;
    }

    fn lex_main(&mut self) {
        let start = self.pos;
        let s = self.src;
        let b = s[start];
        let in_long_template = self.state == State::LongTemplateEntry;
        let kind = match b {
            b' ' | b'\n' | b'\t' | b'\x0c' | b'\r' => {
                let mut p = start + 1;
                while p < s.len() && matches!(s[p], b' ' | b'\n' | b'\t' | b'\x0c' | b'\r') {
                    p += 1;
                }
                self.pos = p;
                WHITE_SPACE
            }
            b'"' => {
                self.push_interpolation_prefix(1);
                return; // no token, continue in STRING_PREFIX
            }
            b'$' => {
                let mut d = 0;
                while self.peek(d) == b'$' {
                    d += 1;
                }
                if self.peek(d) == b'"' {
                    self.pos += d;
                    self.push_interpolation_prefix(d as i32);
                    INTERPOLATION_PREFIX
                } else {
                    let n = self.ident_len_at(start + 1);
                    if n > 0 {
                        self.pos = start + 1 + n;
                        FIELD_IDENTIFIER
                    } else {
                        self.pos += 1;
                        BAD_CHARACTER
                    }
                }
            }
            b'/' => match self.peek(1) {
                b'/' => {
                    let mut p = start + 2;
                    while p < s.len() && s[p] != b'\n' {
                        p += 1;
                    }
                    self.pos = p;
                    EOL_COMMENT
                }
                b'*' => {
                    if self.peek(2) == b'*' && self.peek(3) == b'/' {
                        self.pos += 4;
                        BLOCK_COMMENT
                    } else if self.peek(2) == b'*' {
                        self.lex_block_comment(DOC_COMMENT, 3);
                        return;
                    } else {
                        self.lex_block_comment(BLOCK_COMMENT, 2);
                        return;
                    }
                }
                b'=' => {
                    self.pos += 2;
                    DIVEQ
                }
                _ => {
                    self.pos += 1;
                    DIV
                }
            },
            b'#' => {
                if self.peek(1) == b'!' && start == 0 {
                    let mut p = start + 2;
                    while p < s.len() && s[p] != b'\n' {
                        p += 1;
                    }
                    self.pos = p;
                    SHEBANG_COMMENT
                } else {
                    self.pos += 1;
                    HASH
                }
            }
            b'0'..=b'9' => self.lex_number(),
            b'.' => {
                if self.peek(1).is_ascii_digit() {
                    self.lex_number()
                } else if self.peek(1) == b'.' {
                    if self.peek(2) == b'.' {
                        self.pos += 3;
                        RESERVED
                    } else if self.peek(2) == b'<' {
                        self.pos += 3;
                        RANGE_UNTIL
                    } else {
                        self.pos += 2;
                        RANGE
                    }
                } else {
                    self.pos += 1;
                    DOT
                }
            }
            b'\'' => {
                self.lex_char_literal();
                CHARACTER_LITERAL
            }
            b'`' => {
                let n = self.ident_len_at(start);
                if n > 0 {
                    self.pos += n;
                    IDENTIFIER
                } else {
                    self.pos += 1;
                    self.push_state(State::UnmatchedBacktick);
                    BAD_CHARACTER
                }
            }
            b'{' if in_long_template => {
                self.lbrace_count += 1;
                self.pos += 1;
                LBRACE
            }
            b'}' if in_long_template => {
                self.pos += 1;
                if self.lbrace_count == 0 {
                    self.pop_state();
                    LONG_TEMPLATE_ENTRY_END
                } else {
                    self.lbrace_count -= 1;
                    RBRACE
                }
            }
            b'!' => {
                let n1 = self.peek(1);
                let n2 = self.peek(2);
                if n1 == b'i' && (n2 == b'n' || n2 == b's') {
                    let next = self.char_at(start + 3);
                    if next.is_some_and(is_ident_part) {
                        self.pos += 1;
                        EXCL
                    } else {
                        self.pos += 3;
                        if n2 == b'n' { NOT_IN } else { NOT_IS }
                    }
                } else if n1 == b'=' {
                    if n2 == b'=' {
                        self.pos += 3;
                        EXCLEQEQEQ
                    } else {
                        self.pos += 2;
                        EXCLEQ
                    }
                } else {
                    self.pos += 1;
                    EXCL
                }
            }
            b'a' if self.peek(1) == b's' && self.peek(2) == b'?' => {
                self.pos += 3;
                AS_SAFE
            }
            _ => {
                if let Some(k) = self.operator(b) {
                    k
                } else {
                    let n = self.ident_len_at(start);
                    if n > 0 {
                        self.pos += n;
                        hard_keyword(&s[start..start + n]).unwrap_or(IDENTIFIER)
                    } else {
                        let c = self.char_at(start).unwrap();
                        self.pos += c.len_utf8();
                        BAD_CHARACTER
                    }
                }
            }
        };
        self.emit(kind, start);
    }

    fn operator(&mut self, b: u8) -> Option<SyntaxKind> {
        let n1 = self.peek(1);
        let n2 = self.peek(2);
        let (kind, len) = match b {
            b'=' => match (n1, n2) {
                (b'=', b'=') => (EQEQEQ, 3),
                (b'=', _) => (EQEQ, 2),
                (b'>', _) => (DOUBLE_ARROW, 2),
                _ => (EQ, 1),
            },
            b'+' => match n1 {
                b'+' => (PLUSPLUS, 2),
                b'=' => (PLUSEQ, 2),
                _ => (PLUS, 1),
            },
            b'-' => match n1 {
                b'-' => (MINUSMINUS, 2),
                b'=' => (MINUSEQ, 2),
                b'>' => (ARROW, 2),
                _ => (MINUS, 1),
            },
            b'*' => match n1 {
                b'=' => (MULTEQ, 2),
                _ => (MUL, 1),
            },
            b'%' => match n1 {
                b'=' => (PERCEQ, 2),
                _ => (PERC, 1),
            },
            b'<' => match n1 {
                b'=' => (LTEQ, 2),
                _ => (LT, 1),
            },
            b'>' => match n1 {
                b'=' => (GTEQ, 2),
                _ => (GT, 1),
            },
            b'&' => match n1 {
                b'&' => (ANDAND, 2),
                _ => (AND, 1),
            },
            b'|' => match n1 {
                b'|' => (OROR, 2),
                _ => (OR, 1),
            },
            b':' => match n1 {
                b':' => (COLONCOLON, 2),
                _ => (COLON, 1),
            },
            b';' => match n1 {
                b';' => (DOUBLE_SEMICOLON, 2),
                _ => (SEMICOLON, 1),
            },
            b'[' => (LBRACKET, 1),
            b']' => (RBRACKET, 1),
            b'{' => (LBRACE, 1),
            b'}' => (RBRACE, 1),
            b'(' => (LPAR, 1),
            b')' => (RPAR, 1),
            b'?' => (QUEST, 1),
            b',' => (COMMA, 1),
            b'@' => (AT, 1),
            _ => return None,
        };
        self.pos += len;
        Some(kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(s: &str) -> Vec<(SyntaxKind, &str)> {
        let t = tokenize(s);
        (0..t.len())
            .map(|i| {
                let (a, b) = t.range(i);
                (t.kinds[i], &s[a as usize..b as usize])
            })
            .collect()
    }

    #[test]
    fn basic() {
        assert_eq!(
            lex("val x = 1..2"),
            vec![
                (VAL_KEYWORD, "val"),
                (WHITE_SPACE, " "),
                (IDENTIFIER, "x"),
                (WHITE_SPACE, " "),
                (EQ, "="),
                (WHITE_SPACE, " "),
                (INTEGER_LITERAL, "1"),
                (RANGE, ".."),
                (INTEGER_LITERAL, "2")
            ]
        );
        assert_eq!(lex("1.5f")[0], (FLOAT_LITERAL, "1.5f"));
        assert_eq!(lex(".5")[0], (FLOAT_LITERAL, ".5"));
        assert_eq!(lex("1e10")[0], (FLOAT_LITERAL, "1e10"));
        assert_eq!(lex("0xFFuL")[0], (INTEGER_LITERAL, "0xFFuL"));
        assert_eq!(lex("1.foo")[0], (INTEGER_LITERAL, "1"));
        assert_eq!(lex("x!in y")[1], (NOT_IN, "!in"));
        assert_eq!(lex("x!inner")[1], (EXCL, "!"));
        assert_eq!(lex("x as? y")[2], (AS_SAFE, "as?"));
    }

    #[test]
    fn strings() {
        assert_eq!(
            lex("\"a$b${c}\""),
            vec![
                (OPEN_QUOTE, "\""),
                (REGULAR_STRING_PART, "a"),
                (SHORT_TEMPLATE_ENTRY_START, "$"),
                (IDENTIFIER, "b"),
                (LONG_TEMPLATE_ENTRY_START, "${"),
                (IDENTIFIER, "c"),
                (LONG_TEMPLATE_ENTRY_END, "}"),
                (CLOSING_QUOTE, "\"")
            ]
        );
        assert_eq!(
            lex("\"\"\"a\"\"\"\""),
            vec![(OPEN_QUOTE, "\"\"\""), (REGULAR_STRING_PART, "a"), (REGULAR_STRING_PART, "\""), (CLOSING_QUOTE, "\"\"\"")]
        );
        assert_eq!(
            lex("$$\"$a$$b\""),
            vec![
                (INTERPOLATION_PREFIX, "$$"),
                (OPEN_QUOTE, "\""),
                (REGULAR_STRING_PART, "$"),
                (REGULAR_STRING_PART, "a"),
                (SHORT_TEMPLATE_ENTRY_START, "$$"),
                (IDENTIFIER, "b"),
                (CLOSING_QUOTE, "\"")
            ]
        );
        let v = lex("\"a\nb");
        assert_eq!(v[2], (DANGLING_NEWLINE, ""));
        assert_eq!(v[3], (WHITE_SPACE, "\n"));
    }

    #[test]
    fn comments() {
        assert_eq!(lex("/* a /* b */ c */x")[0], (BLOCK_COMMENT, "/* a /* b */ c */"));
        assert_eq!(lex("/** doc */")[0], (DOC_COMMENT, "/** doc */"));
        assert_eq!(lex("/**/")[0], (BLOCK_COMMENT, "/**/"));
        assert_eq!(lex("/* open")[0], (BLOCK_COMMENT, "/* open"));
    }
}
