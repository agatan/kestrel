//! Java lexer (JLS 21, chapter 3), written from the specification.
//!
//! Produces significant tokens only; comments and whitespace are dropped, except that a token
//! remembers whether a Javadoc comment containing `@deprecated` precedes it (for
//! `isDeprecatedInJavaDoc`). `>` is always a single token: the parser joins adjacent `>`/`=` into
//! shift and comparison operators where an expression needs them, which keeps generics simple.
//! Unicode escapes (JLS 3.3) are translated up front by [`translate_unicode_escapes`].

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TokenKind {
    Identifier,
    /// Reserved keyword; which one is in [`Token::keyword`].
    Keyword,
    IntLiteral,
    LongLiteral,
    FloatLiteral,
    DoubleLiteral,
    CharLiteral,
    StringLiteral,
    TextBlock,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semicolon,
    Comma,
    Dot,
    Ellipsis,
    At,
    ColonColon,
    Question,
    Colon,
    Arrow,
    Eq,
    Gt,
    Lt,
    Bang,
    Tilde,
    Plus,
    Minus,
    Star,
    Slash,
    Amp,
    Bar,
    Caret,
    Percent,
    PlusPlus,
    MinusMinus,
    AmpAmp,
    BarBar,
    EqEq,
    BangEq,
    LtEq,
    LtLt,
    /// Compound assignment other than `>>=`/`>>>=` (which are `>`,`>`,`>=`...): `+=`, `-=`, ...
    AssignOp,
    /// Characters that cannot start a token (reported, then skipped by the parser).
    Unknown,
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Keyword {
    Abstract,
    Assert,
    Boolean,
    Break,
    Byte,
    Case,
    Catch,
    Char,
    Class,
    Const,
    Continue,
    Default,
    Do,
    Double,
    Else,
    Enum,
    Extends,
    Final,
    Finally,
    Float,
    For,
    Goto,
    If,
    Implements,
    Import,
    Instanceof,
    Int,
    Interface,
    Long,
    Native,
    New,
    Package,
    Private,
    Protected,
    Public,
    Return,
    Short,
    Static,
    Strictfp,
    Super,
    Switch,
    Synchronized,
    This,
    Throw,
    Throws,
    Transient,
    Try,
    Void,
    Volatile,
    While,
    True,
    False,
    Null,
    Underscore,
}

impl Keyword {
    fn from_str(s: &str) -> Option<Keyword> {
        use Keyword::*;
        Some(match s {
            "abstract" => Abstract,
            "assert" => Assert,
            "boolean" => Boolean,
            "break" => Break,
            "byte" => Byte,
            "case" => Case,
            "catch" => Catch,
            "char" => Char,
            "class" => Class,
            "const" => Const,
            "continue" => Continue,
            "default" => Default,
            "do" => Do,
            "double" => Double,
            "else" => Else,
            "enum" => Enum,
            "extends" => Extends,
            "final" => Final,
            "finally" => Finally,
            "float" => Float,
            "for" => For,
            "goto" => Goto,
            "if" => If,
            "implements" => Implements,
            "import" => Import,
            "instanceof" => Instanceof,
            "int" => Int,
            "interface" => Interface,
            "long" => Long,
            "native" => Native,
            "new" => New,
            "package" => Package,
            "private" => Private,
            "protected" => Protected,
            "public" => Public,
            "return" => Return,
            "short" => Short,
            "static" => Static,
            "strictfp" => Strictfp,
            "super" => Super,
            "switch" => Switch,
            "synchronized" => Synchronized,
            "this" => This,
            "throw" => Throw,
            "throws" => Throws,
            "transient" => Transient,
            "try" => Try,
            "void" => Void,
            "volatile" => Volatile,
            "while" => While,
            "true" => True,
            "false" => False,
            "null" => Null,
            "_" => Underscore,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub keyword: Option<Keyword>,
    pub start: u32,
    pub end: u32,
    /// A `/** ... @deprecated ... */` comment appears between the previous token and this one.
    pub deprecated_doc: bool,
    /// No whitespace or comment between this token and the next one (joins `>` `>` into `>>`).
    pub adjacent_to_next: bool,
}

impl Token {
    pub fn is(&self, kind: TokenKind) -> bool {
        self.kind == kind
    }

    pub fn is_keyword(&self, k: Keyword) -> bool {
        self.keyword == Some(k)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LexError {
    pub offset: u32,
    pub message: &'static str,
}

/// JLS 3.3: replaces `\uXXXX` escapes (a `\` preceded by an even number of `\`). Returns `None`
/// when the text has none, the common case. Malformed escapes are left as written.
pub fn translate_unicode_escapes(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if !bytes.windows(2).any(|w| w == b"\\u") {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut units: Vec<u16> = Vec::new();
    let mut i = 0;
    let mut backslashes = 0usize;
    // Lone surrogates cannot live in a Rust string: such escapes stay written as `\uXXXX` (they
    // can only be valid inside literals, whose unescaping understands them).
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        for r in char::decode_utf16(units.drain(..)) {
            match r {
                Ok(c) => out.push(c),
                Err(e) => out.push_str(&format!("\\u{:04x}", e.unpaired_surrogate())),
            }
        }
    };
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && backslashes.is_multiple_of(2) && bytes.get(i + 1) == Some(&b'u') {
            let mut j = i + 1;
            while bytes.get(j) == Some(&b'u') {
                j += 1;
            }
            if let Some(hex) = text.get(j..j + 4) {
                if let Ok(v) = u16::from_str_radix(hex, 16) {
                    units.push(v);
                    i = j + 4;
                    backslashes = 0;
                    continue;
                }
            }
            // Not an escape: fall through and copy the backslash.
        }
        flush(&mut units, &mut out);
        backslashes = if b == b'\\' { backslashes + 1 } else { 0 };
        let ch_len = match b {
            0x00..=0x7F => 1,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            _ => 4,
        };
        let end = (i + ch_len).min(bytes.len());
        out.push_str(&text[i..end]);
        i = end;
    }
    flush(&mut units, &mut out);
    Some(out)
}

pub struct Lexed {
    pub tokens: Vec<Token>,
    pub errors: Vec<LexError>,
}

pub fn lex(text: &str) -> Lexed {
    let mut lx = Lexer {
        src: text.as_bytes(),
        text,
        pos: 0,
        tokens: Vec::with_capacity(text.len() / 5),
        errors: Vec::new(),
    };
    lx.run();
    Lexed {
        tokens: lx.tokens,
        errors: lx.errors,
    }
}

struct Lexer<'a> {
    src: &'a [u8],
    text: &'a str,
    pos: usize,
    tokens: Vec<Token>,
    errors: Vec<LexError>,
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$' || (!c.is_ascii() && is_currency_or_connector(c))
}

fn is_ident_part(c: char) -> bool {
    c.is_alphanumeric()
        || c == '_'
        || c == '$'
        || (!c.is_ascii()
            && (is_currency_or_connector(c) || is_identifier_ignorable(c) || is_combining_mark(c)))
}

fn is_currency_or_connector(c: char) -> bool {
    matches!(c, '\u{a2}'..='\u{a5}' | '\u{20a0}'..='\u{20cf}' | '\u{203f}' | '\u{2040}' | '\u{2054}' | '\u{fe33}' | '\u{fe34}' | '\u{fe4d}'..='\u{fe4f}' | '\u{ff3f}' | '\u{ff04}')
}

fn is_identifier_ignorable(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{e}'..='\u{1b}' | '\u{7f}'..='\u{9f}' | '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{feff}')
}

fn is_combining_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{483}'..='\u{487}' | '\u{591}'..='\u{5bd}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{900}'..='\u{903}' | '\u{93a}'..='\u{94f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

impl Lexer<'_> {
    fn peek(&self, off: usize) -> u8 {
        self.src.get(self.pos + off).copied().unwrap_or(0)
    }

    fn error(&mut self, offset: usize, message: &'static str) {
        self.errors.push(LexError {
            offset: offset as u32,
            message,
        });
    }

    fn run(&mut self) {
        let mut deprecated_doc = false;
        loop {
            // Trivia.
            let trivia_start = self.pos;
            loop {
                let c = self.peek(0);
                match c {
                    b' ' | b'\t' | b'\n' | b'\r' | 0x0c => self.pos += 1,
                    b'/' if self.peek(1) == b'/' => {
                        while self.pos < self.src.len()
                            && !matches!(self.src[self.pos], b'\n' | b'\r')
                        {
                            self.pos += 1;
                        }
                    }
                    b'/' if self.peek(1) == b'*' => {
                        let start = self.pos;
                        let is_doc = self.peek(2) == b'*' && self.peek(3) != b'/';
                        self.pos += 2;
                        let mut closed = false;
                        while self.pos < self.src.len() {
                            if self.src[self.pos] == b'*' && self.peek(1) == b'/' {
                                self.pos += 2;
                                closed = true;
                                break;
                            }
                            self.pos += 1;
                        }
                        if !closed {
                            self.error(start, "unterminated comment");
                        }
                        if is_doc
                            && contains_ignore_ascii_case(
                                &self.src[start..self.pos],
                                b"@deprecated",
                            )
                        {
                            deprecated_doc = true;
                        }
                    }
                    // Ctrl-Z at the end of input (JLS 3.5).
                    0x1a if self.pos + 1 == self.src.len() => self.pos += 1,
                    _ => {
                        // Non-ASCII whitespace (e.g. NBSP is not whitespace in Java, but other
                        // separators are treated as such by javac's lexer via isWhitespace).
                        if c >= 0x80 {
                            if let Some(ch) = self.text[self.pos..].chars().next() {
                                if ch.is_whitespace()
                                    && !matches!(ch, '\u{a0}' | '\u{2007}' | '\u{202f}')
                                {
                                    self.pos += ch.len_utf8();
                                    continue;
                                }
                            }
                        }
                        break;
                    }
                }
            }
            if let Some(last) = self.tokens.last_mut() {
                last.adjacent_to_next = trivia_start == self.pos;
            }
            let start = self.pos;
            if start >= self.src.len() {
                self.tokens.push(Token {
                    kind: TokenKind::Eof,
                    keyword: None,
                    start: start as u32,
                    end: start as u32,
                    deprecated_doc,
                    adjacent_to_next: false,
                });
                return;
            }
            let (kind, keyword) = self.token();
            debug_assert!(self.pos > start);
            self.tokens.push(Token {
                kind,
                keyword,
                start: start as u32,
                end: self.pos as u32,
                deprecated_doc,
                adjacent_to_next: false,
            });
            deprecated_doc = false;
        }
    }

    fn token(&mut self) -> (TokenKind, Option<Keyword>) {
        use TokenKind::*;
        let c = self.peek(0);
        let single = |lx: &mut Self, k: TokenKind| {
            lx.pos += 1;
            (k, None)
        };
        match c {
            b'(' => single(self, LParen),
            b')' => single(self, RParen),
            b'{' => single(self, LBrace),
            b'}' => single(self, RBrace),
            b'[' => single(self, LBracket),
            b']' => single(self, RBracket),
            b';' => single(self, Semicolon),
            b',' => single(self, Comma),
            b'@' => single(self, At),
            b'?' => single(self, Question),
            b'~' => single(self, Tilde),
            b'>' => single(self, Gt),
            b'.' => {
                if self.peek(1).is_ascii_digit() {
                    return self.number();
                }
                if self.peek(1) == b'.' && self.peek(2) == b'.' {
                    self.pos += 3;
                    return (Ellipsis, None);
                }
                single(self, Dot)
            }
            b':' => {
                if self.peek(1) == b':' {
                    self.pos += 2;
                    return (ColonColon, None);
                }
                single(self, Colon)
            }
            b'=' => self.op(&[(b"==", EqEq)], Eq),
            b'!' => self.op(&[(b"!=", BangEq)], Bang),
            b'<' => self.op(&[(b"<<=", AssignOp), (b"<<", LtLt), (b"<=", LtEq)], Lt),
            b'+' => self.op(&[(b"++", PlusPlus), (b"+=", AssignOp)], Plus),
            b'-' => self.op(
                &[(b"->", Arrow), (b"--", MinusMinus), (b"-=", AssignOp)],
                Minus,
            ),
            b'*' => self.op(&[(b"*=", AssignOp)], Star),
            b'/' => self.op(&[(b"/=", AssignOp)], Slash),
            b'%' => self.op(&[(b"%=", AssignOp)], Percent),
            b'^' => self.op(&[(b"^=", AssignOp)], Caret),
            b'&' => self.op(&[(b"&&", AmpAmp), (b"&=", AssignOp)], Amp),
            b'|' => self.op(&[(b"||", BarBar), (b"|=", AssignOp)], Bar),
            b'0'..=b'9' => self.number(),
            b'\'' => self.char_literal(),
            b'"' => {
                if self.peek(1) == b'"' && self.peek(2) == b'"' {
                    self.text_block()
                } else {
                    self.string_literal()
                }
            }
            _ => {
                let ch = self.text[self.pos..].chars().next().unwrap_or('\u{0}');
                if is_ident_start(ch) {
                    let start = self.pos;
                    self.pos += ch.len_utf8();
                    while let Some(ch) = self.text[self.pos..].chars().next() {
                        if !is_ident_part(ch) {
                            break;
                        }
                        self.pos += ch.len_utf8();
                    }
                    let word = &self.text[start..self.pos];
                    match self::Keyword::from_str(word) {
                        Some(k) => (Keyword, Some(k)),
                        None => (Identifier, None),
                    }
                } else {
                    self.error(self.pos, "unexpected character");
                    self.pos += ch.len_utf8().max(1);
                    (Unknown, None)
                }
            }
        }
    }

    fn op(
        &mut self,
        candidates: &[(&[u8], TokenKind)],
        fallback: TokenKind,
    ) -> (TokenKind, Option<Keyword>) {
        for (text, kind) in candidates {
            if self.src[self.pos..].starts_with(text) {
                self.pos += text.len();
                return (*kind, None);
            }
        }
        self.pos += 1;
        (fallback, None)
    }

    /// JLS 3.10.1 / 3.10.2. The token kind decides the type; the value is computed later.
    fn number(&mut self) -> (TokenKind, Option<Keyword>) {
        let start = self.pos;
        let is_digit_or_us =
            |c: u8, hex: bool| c.is_ascii_digit() || c == b'_' || (hex && c.is_ascii_hexdigit());
        if self.peek(0) == b'0' && matches!(self.peek(1), b'x' | b'X') {
            self.pos += 2;
            while is_digit_or_us(self.peek(0), true) {
                self.pos += 1;
            }
            let mut is_float = false;
            if self.peek(0) == b'.' {
                is_float = true;
                self.pos += 1;
                while is_digit_or_us(self.peek(0), true) {
                    self.pos += 1;
                }
            }
            if matches!(self.peek(0), b'p' | b'P') {
                is_float = true;
                self.pos += 1;
                if matches!(self.peek(0), b'+' | b'-') {
                    self.pos += 1;
                }
                while is_digit_or_us(self.peek(0), false) {
                    self.pos += 1;
                }
            }
            return self.number_suffix(start, is_float);
        }
        if self.peek(0) == b'0' && matches!(self.peek(1), b'b' | b'B') {
            self.pos += 2;
            while is_digit_or_us(self.peek(0), false) {
                self.pos += 1;
            }
            return self.number_suffix(start, false);
        }
        let mut is_float = false;
        while is_digit_or_us(self.peek(0), false) {
            self.pos += 1;
        }
        if self.peek(0) == b'.' && self.peek(1) != b'.' {
            // `1.` is a double literal, but `1..` cannot occur; `x.1.y` is never valid Java either.
            is_float = true;
            self.pos += 1;
            while is_digit_or_us(self.peek(0), false) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(0), b'e' | b'E') {
            let save = self.pos;
            self.pos += 1;
            if matches!(self.peek(0), b'+' | b'-') {
                self.pos += 1;
            }
            if self.peek(0).is_ascii_digit() {
                is_float = true;
                while is_digit_or_us(self.peek(0), false) {
                    self.pos += 1;
                }
            } else {
                self.pos = save;
            }
        }
        self.number_suffix(start, is_float)
    }

    fn number_suffix(&mut self, start: usize, is_float: bool) -> (TokenKind, Option<Keyword>) {
        let kind = match self.peek(0) {
            b'l' | b'L' if !is_float => {
                self.pos += 1;
                TokenKind::LongLiteral
            }
            b'f' | b'F' => {
                self.pos += 1;
                TokenKind::FloatLiteral
            }
            b'd' | b'D' => {
                self.pos += 1;
                TokenKind::DoubleLiteral
            }
            _ if is_float => TokenKind::DoubleLiteral,
            _ => TokenKind::IntLiteral,
        };
        // Glued identifier characters make the literal malformed (`123abc`); consume them so the
        // parser sees one bad token rather than two.
        let mut glued = false;
        while let Some(ch) = self.text[self.pos..].chars().next() {
            if !(ch.is_alphanumeric() || ch == '_') {
                break;
            }
            glued = true;
            self.pos += ch.len_utf8();
        }
        if glued {
            self.error(start, "malformed number literal");
        }
        (kind, None)
    }

    fn char_literal(&mut self) -> (TokenKind, Option<Keyword>) {
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.src.len() {
            match self.src[self.pos] {
                b'\\' => self.pos += 2,
                b'\'' => {
                    self.pos += 1;
                    return (TokenKind::CharLiteral, None);
                }
                b'\n' | b'\r' => break,
                _ => self.pos += 1,
            }
        }
        self.pos = self.pos.min(self.src.len());
        self.error(start, "unterminated character literal");
        (TokenKind::CharLiteral, None)
    }

    fn string_literal(&mut self) -> (TokenKind, Option<Keyword>) {
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.src.len() {
            match self.src[self.pos] {
                b'\\' => self.pos += 2,
                b'"' => {
                    self.pos += 1;
                    return (TokenKind::StringLiteral, None);
                }
                b'\n' | b'\r' => break,
                _ => self.pos += 1,
            }
        }
        self.pos = self.pos.min(self.src.len());
        self.error(start, "unterminated string literal");
        (TokenKind::StringLiteral, None)
    }

    fn text_block(&mut self) -> (TokenKind, Option<Keyword>) {
        let start = self.pos;
        self.pos += 3;
        while self.pos < self.src.len() {
            match self.src[self.pos] {
                b'\\' => self.pos += 2,
                b'"' if self.peek(1) == b'"' && self.peek(2) == b'"' => {
                    self.pos += 3;
                    return (TokenKind::TextBlock, None);
                }
                _ => self.pos += 1,
            }
        }
        self.pos = self.pos.min(self.src.len());
        self.error(start, "unterminated text block");
        (TokenKind::TextBlock, None)
    }
}

fn contains_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(s: &str) -> Vec<TokenKind> {
        lex(s).tokens.iter().map(|t| t.kind).collect()
    }

    #[test]
    fn basic_tokens() {
        use TokenKind::*;
        assert_eq!(
            kinds("a.b(1L, 2.0f, 0x1p3, 'c', \"s\\\"\") -> x::y ... >>= @"),
            vec![
                Identifier,
                Dot,
                Identifier,
                LParen,
                LongLiteral,
                Comma,
                FloatLiteral,
                Comma,
                DoubleLiteral,
                Comma,
                CharLiteral,
                Comma,
                StringLiteral,
                RParen,
                Arrow,
                Identifier,
                ColonColon,
                Identifier,
                Ellipsis,
                Gt,
                Gt,
                Eq,
                At,
                Eof
            ]
        );
    }

    #[test]
    fn text_blocks_and_comments() {
        let l = lex("/** @Deprecated use x */ class /* } */ A { String s = \"\"\"\n  }\"\n  \"\"\"; // }\n}");
        assert!(l.errors.is_empty());
        assert!(l.tokens[0].deprecated_doc);
        assert!(!l.tokens[1].deprecated_doc);
        assert_eq!(
            l.tokens
                .iter()
                .filter(|t| t.kind == TokenKind::RBrace)
                .count(),
            1
        );
    }

    #[test]
    fn unicode_escapes() {
        assert_eq!(
            translate_unicode_escapes("a\\u0041b").as_deref(),
            Some("aAb")
        );
        assert_eq!(
            translate_unicode_escapes("\\\\u0041").as_deref(),
            Some("\\\\u0041")
        );
        assert_eq!(
            translate_unicode_escapes("\\uuuu0041").as_deref(),
            Some("A")
        );
        assert_eq!(
            translate_unicode_escapes("\\uD83D\\uDE00").as_deref(),
            Some("\u{1F600}")
        );
        assert_eq!(translate_unicode_escapes("plain"), None);
    }

    #[test]
    fn adjacency() {
        let l = lex("a >> b > >c");
        let gts: Vec<_> = l
            .tokens
            .iter()
            .filter(|t| t.kind == TokenKind::Gt)
            .collect();
        assert!(gts[0].adjacent_to_next);
        assert!(!gts[2].adjacent_to_next);
    }

    #[test]
    fn never_panics_on_garbage() {
        for s in [
            "'",
            "\"",
            "\"\"\"",
            "/*",
            "0x",
            "1e",
            "1.e+",
            "\u{0}\u{7f}é€",
            "\\u12",
            "'\\",
            "0b_",
        ] {
            let _ = lex(s);
        }
    }
}
