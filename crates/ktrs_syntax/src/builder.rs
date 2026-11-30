//! Emulation of IntelliJ's `PsiBuilderImpl` + Kotlin's `SemanticWhitespaceAwarePsiBuilderImpl`.
//!
//! The parser (a port of the Kotlin compiler's `KotlinParsing`) drives this builder through
//! markers exactly as it drives `PsiBuilder`. Tree construction (`finish`) reproduces
//! `PsiBuilderImpl.balanceWhiteSpaces` so that whitespace and comments are bound to the same
//! nodes as in the Kotlin PSI. The whitespace binders are ports of
//! `KotlinWhitespaceAndCommentsBinders.kt` (Kotlin project, Apache-2.0).

use std::borrow::Cow;

use crate::kind::SyntaxKind::{self, *};
use crate::kind::TokenSet;
use crate::lexer::{Saved, Tokens};
use crate::tree::{Columns, SyntaxTree};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Marker(u32);

/// Whitespace/comment edge binders.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Binder {
    DefaultLeft,
    DefaultRight,
    GreedyRight,
    PrecedingComments,
    PrecedingDocComments,
    TrailingComments,
    PrecedingAllComments,
    TrailingAllComments,
    DoNotBindAnything,
    BindFirstShebangWithWhitespaceOnly,
    PrecedingAll,
    TrailingAll,
}

fn line_breaks(s: &str) -> usize {
    s.bytes().filter(|&b| b == b'\n').count()
}

impl Binder {
    /// Returns the edge position within `tokens` (0..=len).
    fn edge<'s>(self, tokens: &[SyntaxKind], text: &dyn Fn(usize) -> &'s str) -> usize {
        let n = tokens.len();
        match self {
            Binder::DefaultLeft => n,
            Binder::DefaultRight => 0,
            Binder::GreedyRight => n,
            Binder::DoNotBindAnything => 0,
            Binder::PrecedingAll => 0,
            Binder::TrailingAll => n,
            Binder::PrecedingDocComments => {
                if n == 0 {
                    return 0;
                }
                for idx in (0..n).rev() {
                    if tokens[idx] == DOC_COMMENT {
                        return idx;
                    }
                }
                n
            }
            Binder::PrecedingComments => {
                if n == 0 {
                    return 0;
                }
                for idx in (0..n).rev() {
                    if tokens[idx] == DOC_COMMENT {
                        return idx;
                    }
                }
                let mut result = n;
                for idx in (0..n).rev() {
                    let t = tokens[idx];
                    if t == WHITE_SPACE {
                        if line_breaks(text(idx)) > 1 {
                            break;
                        }
                    } else if TokenSet::COMMENTS.contains(t) {
                        if idx == 0 || (tokens[idx - 1] == WHITE_SPACE && text(idx - 1).contains('\n')) {
                            result = idx;
                        }
                    } else {
                        break;
                    }
                }
                result
            }
            Binder::TrailingComments => {
                if n == 0 {
                    return 0;
                }
                let mut result = 0;
                for idx in 0..n {
                    let t = tokens[idx];
                    if t == WHITE_SPACE {
                        if text(idx).contains('\n') {
                            break;
                        }
                    } else if t == EOL_COMMENT || t == BLOCK_COMMENT {
                        result = idx + 1;
                    } else {
                        break;
                    }
                }
                result
            }
            Binder::PrecedingAllComments => {
                if n == 0 {
                    return 0;
                }
                if tokens[0] == WHITE_SPACE {
                    1
                } else {
                    0
                }
            }
            Binder::TrailingAllComments => {
                if n == 0 {
                    return 0;
                }
                if tokens[n - 1] == WHITE_SPACE {
                    n - 1
                } else {
                    n
                }
            }
            Binder::BindFirstShebangWithWhitespaceOnly => {
                if tokens.first() == Some(&SHEBANG_COMMENT) {
                    if tokens.get(1) == Some(&WHITE_SPACE) {
                        2
                    } else {
                        1
                    }
                } else {
                    0
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ProdKind {
    Start,
    Done,
    /// `PsiBuilder.error(message)`: an empty error element.
    ErrorItem,
}

/// A production. While parsing, productions form a doubly linked list in the `prods` arena (so
/// that `precede`, `drop` and `rollbackTo` are O(1)); `finish` linearizes it.
#[derive(Clone, Copy, Debug)]
struct Prod {
    kind: ProdKind,
    /// Marker id (Start/Done) or message id (ErrorItem).
    id: u32,
    lexeme: u32,
    prev: u32,
    next: u32,
}

const NIL: u32 = u32::MAX;

#[derive(Clone, Debug)]
struct MarkerData {
    kind: SyntaxKind,
    left: Binder,
    right: Binder,
    collapsed: bool,
    message: Option<u32>,
    lexeme: u32,
    /// Arena index of the marker's start production.
    start: u32,
    /// Root of a lazily reparsed element: it was built by a separate `PsiBuilder`.
    lazy_root: bool,
}

pub struct Builder<'t> {
    text: &'t str,
    kinds: Vec<SyntaxKind>,
    starts: Vec<u32>,
    /// Current raw lexeme index (always skipped past whitespace and comments).
    cur: usize,
    prods: Vec<Prod>,
    head: u32,
    tail: u32,
    markers: Vec<MarkerData>,
    messages: Vec<Cow<'static, str>>,
    newlines_enabled: Vec<bool>,
    join_complex: Vec<bool>,
    /// Cached `tt()`.
    cur_tt: SyntaxKind,
    /// Cached top of `join_complex`.
    joining: bool,
    /// Cached top of `eof_limits` (`u32::MAX` when not truncated).
    trunc_limit: u32,
    /// Offsets beyond which the truncated builder reports EOF (stack; innermost last). Only the
    /// entries from `eof_base` on belong to the current lazy-reparse region.
    eof_limits: Vec<u32>,
    eof_base: usize,
    /// Effective lexeme count: the end of the current lazy-reparse region (see `enter_lazy`).
    end: usize,
    /// Token kinds as produced by the lexer (before any soft keyword remapping).
    orig_kinds: Vec<SyntaxKind>,
    lazy_frames: Vec<LazyFrame>,
    /// For each lexeme, the soft keyword with the same text (`EOF` if none, `BAD_CHARACTER` if not
    /// computed yet).
    soft_keywords: Vec<SyntaxKind>,
    /// For each `LBRACE` lexeme, the matching `RBRACE` lexeme (or `NIL`).
    brace_match: Vec<u32>,
    /// For each lexeme index `i`, the first brace lexeme at or after `i` (`len` if none).
    next_brace: Vec<u32>,
}

struct LazyFrame {
    end: usize,
    eof_base: usize,
    /// Last production before the region (its root marker start follows it).
    tail_before: u32,
}

const COMPLEX_TOKENS: TokenSet = TokenSet::new(&[SAFE_ACCESS, ERROR_SAFE_ACCESS, ELVIS, EXCLEXCL]);

/// The buffers of one parse, kept by a [`crate::SyntaxParser`] so that the next parse reuses
/// their capacity. A parse takes them out and gives them back when it is done, so a parse that
/// panics leaves empty buffers behind.
#[derive(Default)]
pub(crate) struct Scratch {
    pub(crate) tokens: Tokens,
    pub(crate) lex_stack: Vec<Saved>,
    pub(crate) columns: Columns,
    orig_kinds: Vec<SyntaxKind>,
    prods: Vec<Prod>,
    markers: Vec<MarkerData>,
    messages: Vec<Cow<'static, str>>,
    newlines_enabled: Vec<bool>,
    join_complex: Vec<bool>,
    eof_limits: Vec<u32>,
    lazy_frames: Vec<LazyFrame>,
    soft_keywords: Vec<SyntaxKind>,
    brace_match: Vec<u32>,
    next_brace: Vec<u32>,
    open: Vec<usize>,
    stack: Vec<u32>,
    lazy_error_index_stack: Vec<(u32, usize)>,
}

impl Scratch {
    /// Tokens of the largest file whose buffers are kept: a thread that once parsed a huge
    /// (generated) file does not hold its memory for good.
    const MAX_KEPT_TOKENS: usize = 1 << 20;

    pub(crate) fn trim(&mut self) {
        if self.tokens.kinds.capacity() > Self::MAX_KEPT_TOKENS || self.prods.capacity() > 2 * Self::MAX_KEPT_TOKENS {
            *self = Scratch::default();
        }
    }
}

/// `v` cleared, with the capacity it had in the scratch buffers.
fn reuse<T>(v: &mut Vec<T>) -> Vec<T> {
    let mut v = std::mem::take(v);
    v.clear();
    v
}

impl<'t> Builder<'t> {
    pub fn new(text: &'t str, tokens: Tokens) -> Self {
        Builder::with_scratch(text, &mut Scratch { tokens, ..Scratch::default() })
    }

    /// A builder over the tokens in `s.tokens`, with the buffers of `s`.
    pub(crate) fn with_scratch(text: &'t str, s: &mut Scratch) -> Self {
        let kinds = std::mem::take(&mut s.tokens.kinds);
        let starts = std::mem::take(&mut s.tokens.starts);
        let end = kinds.len();
        let mut orig_kinds = reuse(&mut s.orig_kinds);
        orig_kinds.extend_from_slice(&kinds);
        let mut brace_match = reuse(&mut s.brace_match);
        brace_match.resize(end, NIL);
        let mut next_brace = reuse(&mut s.next_brace);
        next_brace.resize(end + 1, end as u32);
        let mut open = reuse(&mut s.open);
        for (i, &k) in orig_kinds.iter().enumerate() {
            match k {
                LBRACE => open.push(i),
                RBRACE => {
                    if let Some(l) = open.pop() {
                        brace_match[l] = i as u32;
                    }
                }
                _ => {}
            }
        }
        s.open = open;
        let mut soft_keywords = reuse(&mut s.soft_keywords);
        soft_keywords.resize(end, BAD_CHARACTER);
        for i in (0..end).rev() {
            next_brace[i] = if matches!(orig_kinds[i], LBRACE | RBRACE) { i as u32 } else { next_brace[i + 1] };
        }
        let mut newlines_enabled = reuse(&mut s.newlines_enabled);
        newlines_enabled.push(true);
        let mut join_complex = reuse(&mut s.join_complex);
        join_complex.push(true);
        let mut b = Builder {
            text,
            kinds,
            starts,
            cur: 0,
            prods: reuse(&mut s.prods),
            head: NIL,
            tail: NIL,
            markers: reuse(&mut s.markers),
            messages: reuse(&mut s.messages),
            newlines_enabled,
            join_complex,
            joining: true,
            cur_tt: EOF,
            trunc_limit: u32::MAX,
            eof_limits: reuse(&mut s.eof_limits),
            eof_base: 0,
            end,
            orig_kinds,
            lazy_frames: reuse(&mut s.lazy_frames),
            soft_keywords,
            brace_match,
            next_brace,
        };
        b.skip_ws();
        b
    }

    /// The innermost EOF limit of the current lazy-reparse region.
    #[inline]
    fn eof_top(&self) -> Option<u32> {
        if self.eof_limits.len() > self.eof_base {
            self.eof_limits.last().copied()
        } else {
            None
        }
    }

    #[inline]
    fn skip_ws(&mut self) {
        while self.cur < self.end && self.kinds[self.cur].is_trivia() {
            self.cur += 1;
        }
        self.refresh_tt();
    }

    /// Recomputes the cached `tt()`; called whenever the position, the current token kind or the
    /// joining/truncation state changes.
    #[inline]
    fn refresh_tt(&mut self) {
        self.cur_tt = if self.eof() {
            EOF
        } else if self.joining {
            self.joined(self.kinds[self.cur], self.cur as isize + 1)
        } else {
            self.kinds[self.cur]
        };
    }

    #[inline]
    fn raw_kind(&self, idx: isize) -> SyntaxKind {
        if idx < 0 || idx as usize >= self.end {
            EOF
        } else {
            self.kinds[idx as usize]
        }
    }

    // ---------------------------------------------------------------- PsiBuilder API

    #[inline]
    fn raw_eof(&self) -> bool {
        self.cur >= self.end
    }

    #[inline]
    pub fn eof(&self) -> bool {
        self.raw_eof() || self.starts[self.cur] >= self.trunc_limit
    }

    #[inline]
    fn joining(&self) -> bool {
        self.joining
    }

    fn sync_state_cache(&mut self) {
        self.joining = *self.join_complex.last().unwrap();
        self.trunc_limit = self.eof_top().unwrap_or(u32::MAX);
        self.refresh_tt();
    }

    /// `getTokenType()` with complex token joining; `EOF` at end.
    #[inline]
    pub fn tt(&self) -> SyntaxKind {
        self.cur_tt
    }

    #[inline]
    fn joined(&self, raw: SyntaxKind, next_raw_idx: isize) -> SyntaxKind {
        match raw {
            QUEST => match self.raw_kind(next_raw_idx) {
                DOT => SAFE_ACCESS,
                COLON => ELVIS,
                _ => raw,
            },
            EXCL if self.raw_kind(next_raw_idx) == EXCL => EXCLEXCL,
            OR if self.raw_kind(next_raw_idx) == DOT => ERROR_SAFE_ACCESS,
            _ => raw,
        }
    }

    /// The soft keyword whose text equals the current token's text
    /// (`SOFT_KEYWORD_TEXTS.get(getTokenText())`), for a current token lexed as an identifier.
    #[inline]
    pub fn current_soft_keyword(&mut self) -> Option<SyntaxKind> {
        if self.eof() {
            return None;
        }
        let mut k = self.soft_keywords[self.cur];
        if k == BAD_CHARACTER {
            let text = &self.text[self.starts[self.cur] as usize..self.starts[self.cur + 1] as usize];
            k = SyntaxKind::soft_keyword_from_text(text).unwrap_or(EOF);
            self.soft_keywords[self.cur] = k;
        }
        (k != EOF).then_some(k)
    }

    pub fn token_text(&self) -> Option<&'t str> {
        if self.eof() {
            return None;
        }
        if self.joining() {
            match self.tt() {
                ELVIS => return Some("?:"),
                SAFE_ACCESS => return Some("?."),
                ERROR_SAFE_ACCESS => return Some("|."),
                EXCLEXCL => return Some("!!"),
                _ => {}
            }
        }
        let (a, b) = (self.starts[self.cur] as usize, self.starts[self.cur + 1] as usize);
        Some(&self.text[a..b])
    }

    fn raw_advance(&mut self) {
        if self.cur < self.end {
            self.cur += 1;
        }
        self.skip_ws();
    }

    pub fn advance_lexer(&mut self) {
        if self.raw_eof() {
            return;
        }
        if !self.joining() {
            self.raw_advance();
            return;
        }
        // `SemanticWhitespaceAwarePsiBuilderImpl.getTokenType()`: not affected by truncation.
        let tt = self.joined(self.kinds[self.cur], self.cur as isize + 1);
        if COMPLEX_TOKENS.contains(tt) {
            let m = self.mark();
            self.raw_advance();
            self.raw_advance();
            self.collapse(m, tt);
        } else {
            self.raw_advance();
        }
    }

    /// `lookAhead(steps)`: non-trivia token `steps` ahead (with joining).
    pub fn lookahead(&self, steps: usize) -> SyntaxKind {
        if let Some(limit) = self.eof_top() {
            // Truncated builder semantics.
            if self.eof() {
                return EOF;
            }
            let raw = self.raw_lookahead_steps(steps);
            if self.raw_token_type_start(raw as isize) >= limit {
                return EOF;
            }
            return self.raw_lookup(raw as isize);
        }
        if !self.joining() {
            return self.plain_lookahead(steps);
        }
        if COMPLEX_TOKENS.contains(self.tt()) {
            return self.plain_lookahead(steps + 1);
        }
        // getJoinedTokenType(super.lookAhead(steps), 2): note the raw lookup is relative to the
        // *current* lexeme, mirroring the original implementation.
        let t = self.plain_lookahead(steps);
        self.joined(t, self.cur as isize + 2)
    }

    fn raw_lookahead_steps(&self, mut steps: usize) -> usize {
        let mut cur = 0usize;
        while steps > 0 {
            cur += 1;
            let mut t = self.raw_lookup(cur as isize);
            while t != EOF && t.is_trivia() {
                cur += 1;
                t = self.raw_lookup(cur as isize);
            }
            steps -= 1;
        }
        cur
    }

    /// PsiBuilderImpl.lookAhead: skips whitespace/comments.
    fn plain_lookahead(&self, mut steps: usize) -> SyntaxKind {
        let mut idx = self.cur;
        while steps > 0 {
            idx += 1;
            while idx < self.end && self.kinds[idx].is_trivia() {
                idx += 1;
            }
            steps -= 1;
        }
        if idx < self.end {
            self.kinds[idx]
        } else {
            EOF
        }
    }

    #[inline]
    pub fn raw_lookup(&self, steps: isize) -> SyntaxKind {
        self.raw_kind(self.cur as isize + steps)
    }

    #[inline]
    pub fn raw_token_type_start(&self, steps: isize) -> u32 {
        let idx = self.cur as isize + steps;
        if idx < 0 {
            return 0;
        }
        let idx = (idx as usize).min(self.end);
        self.starts[idx]
    }

    #[inline]
    pub fn current_offset(&self) -> u32 {
        self.starts[self.cur.min(self.end)]
    }

    /// Number of raw lexemes consumed so far (used as "current offset" in raw_lookup loops).
    #[inline]
    pub fn current_lexeme(&self) -> usize {
        self.cur
    }

    pub fn remap_current_token(&mut self, kind: SyntaxKind) {
        if self.cur < self.end {
            self.kinds[self.cur] = kind;
        }
        self.refresh_tt();
    }

    pub fn original_text(&self) -> &'t str {
        self.text
    }

    // ---------------------------------------------------------------- newlines / joining

    pub fn newline_before_current_token(&self) -> bool {
        if !*self.newlines_enabled.last().unwrap() {
            return false;
        }
        // The truncated builder delegates this call, so its EOF position is not taken into account.
        if self.raw_eof() {
            return true;
        }
        let mut i = self.cur;
        while i > 0 {
            i -= 1;
            let k = self.kinds[i];
            if k.is_comment() {
                continue;
            }
            if k != WHITE_SPACE {
                break;
            }
            let (a, b) = (self.starts[i] as usize, self.starts[i + 1] as usize);
            if self.text.as_bytes()[a..b].contains(&b'\n') {
                return true;
            }
        }
        false
    }

    pub fn disable_newlines(&mut self) {
        self.newlines_enabled.push(false);
    }
    pub fn enable_newlines(&mut self) {
        self.newlines_enabled.push(true);
    }
    pub fn restore_newlines_state(&mut self) {
        assert!(self.newlines_enabled.len() > 1);
        self.newlines_enabled.pop();
    }
    pub fn newlines_stack_len(&self) -> usize {
        self.newlines_enabled.len()
    }
    pub fn enable_joining_complex_tokens(&mut self) {
        self.join_complex.push(true);
        self.sync_state_cache();
    }
    pub fn disable_joining_complex_tokens(&mut self) {
        self.join_complex.push(false);
        self.sync_state_cache();
    }
    pub fn restore_joining_complex_tokens_state(&mut self) {
        self.join_complex.pop();
        self.sync_state_cache();
    }

    /// Emulates IntelliJ's lazy reparse of a collapsed `BLOCK`/`LAMBDA_EXPRESSION`: the region
    /// starting at the current token and ending before raw lexeme `end` is parsed as if it were a
    /// separate file (fresh lexer token kinds, no truncation, joining enabled, EOF at `end`).
    pub fn enter_lazy(&mut self, end: usize) {
        debug_assert!(end <= self.end && self.cur <= end);
        self.kinds[self.cur..end].copy_from_slice(&self.orig_kinds[self.cur..end]);
        self.lazy_frames.push(LazyFrame { end: self.end, eof_base: self.eof_base, tail_before: self.tail });
        self.eof_base = self.eof_limits.len();
        self.end = end;
        self.join_complex.push(true);
        self.newlines_enabled.push(true);
        self.sync_state_cache();
    }

    /// Leaves the region entered by `enter_lazy`. Tokens the reparse left unconsumed are
    /// included in the region's root node (the last `done` marker), like `PsiBuilderImpl` does.
    pub fn exit_lazy(&mut self) {
        if self.cur < self.end {
            let last = &mut self.prods[self.tail as usize];
            debug_assert_eq!(last.kind, ProdKind::Done);
            last.lexeme = self.end as u32;
            self.cur = self.end;
        }
        let frame = self.lazy_frames.pop().expect("unbalanced exit_lazy");
        let root_idx = if frame.tail_before == NIL { self.head } else { self.prods[frame.tail_before as usize].next };
        let root = self.prods[root_idx as usize];
        debug_assert_eq!(root.kind, ProdKind::Start);
        self.markers[root.id as usize].lazy_root = true;
        self.end = frame.end;
        self.eof_limits.truncate(self.eof_base);
        self.eof_base = frame.eof_base;
        self.join_complex.pop();
        self.newlines_enabled.pop();
        self.sync_state_cache();
        self.skip_ws();
    }

    /// Fast path of `KotlinParsing.advanceBalancedBlock` (brace count 1 at the current position):
    /// moves past the `}` closing the current block. Returns `false` without moving when the
    /// block is not closed before EOF (the caller then runs the token-by-token loop).
    pub fn skip_balanced_block(&mut self) -> bool {
        if self.eof_top().is_some() {
            return false;
        }
        let mut i = self.cur;
        loop {
            let nb = self.next_brace[i.min(self.end)] as usize;
            if nb >= self.end {
                return false;
            }
            if self.kinds[nb] == RBRACE {
                self.cur = nb + 1;
                self.skip_ws();
                return true;
            }
            let m = self.brace_match[nb];
            if m == NIL || m as usize >= self.end {
                return false;
            }
            i = m as usize + 1;
        }
    }

    /// Raw lexeme index just past the last non-trivia token before the current position.
    pub fn last_consumed_end(&self) -> usize {
        let mut i = self.cur;
        while i > 0 && self.kinds[i - 1].is_trivia() {
            i -= 1;
        }
        i
    }

    pub fn push_eof_limit(&mut self, offset: u32) {
        self.eof_limits.push(offset);
        self.sync_state_cache();
    }
    pub fn pop_eof_limit(&mut self) {
        // The limits below `eof_base` belong to the builders enclosing a lazy-reparse region.
        if self.eof_limits.len() > self.eof_base {
            self.eof_limits.pop();
        }
        self.sync_state_cache();
    }

    // ---------------------------------------------------------------- markers

    fn push_back(&mut self, kind: ProdKind, id: u32, lexeme: u32) -> u32 {
        let idx = self.prods.len() as u32;
        self.prods.push(Prod { kind, id, lexeme, prev: self.tail, next: NIL });
        if self.tail == NIL {
            self.head = idx;
        } else {
            self.prods[self.tail as usize].next = idx;
        }
        self.tail = idx;
        idx
    }

    fn insert_before(&mut self, node: u32, kind: ProdKind, id: u32, lexeme: u32) -> u32 {
        let idx = self.prods.len() as u32;
        let prev = self.prods[node as usize].prev;
        self.prods.push(Prod { kind, id, lexeme, prev, next: node });
        if prev == NIL {
            self.head = idx;
        } else {
            self.prods[prev as usize].next = idx;
        }
        self.prods[node as usize].prev = idx;
        idx
    }

    fn new_marker(&mut self, lexeme: u32) -> Marker {
        let id = self.markers.len() as u32;
        self.markers.push(MarkerData {
            kind: ERROR_ELEMENT,
            left: Binder::DefaultLeft,
            right: Binder::DefaultRight,
            collapsed: false,
            message: None,
            lexeme,
            start: NIL,
            lazy_root: false,
        });
        Marker(id)
    }

    pub fn mark(&mut self) -> Marker {
        let m = self.new_marker(self.cur as u32);
        self.markers[m.0 as usize].start = self.push_back(ProdKind::Start, m.0, self.cur as u32);
        m
    }

    pub fn done(&mut self, m: Marker, kind: SyntaxKind) {
        self.markers[m.0 as usize].kind = kind;
        self.bind_empty_left_bound(m, self.cur);
        self.push_back(ProdKind::Done, m.0, self.cur as u32);
    }

    /// `processDone`: empty elements of left-bound types (`IElementType.isLeftBound()`: the error
    /// element and Kotlin's `KtLeftBoundNodeType`s) are bound to the preceding whitespace.
    fn bind_empty_left_bound(&mut self, m: Marker, end: usize) {
        let md = &mut self.markers[m.0 as usize];
        if matches!(md.kind, ERROR_ELEMENT | CONSTRUCTOR_DELEGATION_CALL | CONSTRUCTOR_DELEGATION_REFERENCE)
            && self.kinds[(md.lexeme as usize).min(end)..end].iter().all(|k| k.is_trivia())
        {
            md.left = Binder::DefaultRight;
        }
    }

    pub fn collapse(&mut self, m: Marker, kind: SyntaxKind) {
        self.done(m, kind);
        self.markers[m.0 as usize].collapsed = true;
    }

    pub fn drop(&mut self, m: Marker) {
        let node = self.markers[m.0 as usize].start;
        let Prod { prev, next, .. } = self.prods[node as usize];
        if prev == NIL {
            self.head = next;
        } else {
            self.prods[prev as usize].next = next;
        }
        if next == NIL {
            self.tail = prev;
        } else {
            self.prods[next as usize].prev = prev;
        }
    }

    pub fn rollback_to(&mut self, m: Marker) {
        let (lexeme, start) = (self.markers[m.0 as usize].lexeme, self.markers[m.0 as usize].start);
        self.cur = lexeme as usize;
        self.refresh_tt();
        let prev = self.prods[start as usize].prev;
        self.tail = prev;
        if prev == NIL {
            self.head = NIL;
        } else {
            self.prods[prev as usize].next = NIL;
        }
    }

    pub fn precede(&mut self, m: Marker) -> Marker {
        let md = &self.markers[m.0 as usize];
        let (lexeme, node) = (md.lexeme, md.start);
        let p = self.new_marker(lexeme);
        self.markers[p.0 as usize].start = self.insert_before(node, ProdKind::Start, p.0, lexeme);
        p
    }

    pub fn done_before(&mut self, m: Marker, kind: SyntaxKind, before: Marker) {
        self.markers[m.0 as usize].kind = kind;
        let bd = &self.markers[before.0 as usize];
        let (lexeme, node) = (bd.lexeme, bd.start);
        self.bind_empty_left_bound(m, lexeme as usize);
        self.insert_before(node, ProdKind::Done, m.0, lexeme);
    }

    fn intern_message(&mut self, msg: impl Into<Cow<'static, str>>) -> u32 {
        self.messages.push(msg.into());
        (self.messages.len() - 1) as u32
    }

    /// `marker.error(message)`.
    pub fn error_marker(&mut self, m: Marker, msg: impl Into<Cow<'static, str>>) {
        let id = self.intern_message(msg);
        self.markers[m.0 as usize].message = Some(id);
        self.done(m, ERROR_ELEMENT);
    }

    /// `marker.errorBefore(message, before)`.
    pub fn error_before(&mut self, m: Marker, msg: impl Into<Cow<'static, str>>, before: Marker) {
        let id = self.intern_message(msg);
        self.markers[m.0 as usize].message = Some(id);
        self.done_before(m, ERROR_ELEMENT, before);
    }

    /// `builder.error(message)`.
    pub fn error(&mut self, msg: impl Into<Cow<'static, str>>) {
        if self.tail != NIL {
            let last = self.prods[self.tail as usize];
            if last.kind == ProdKind::ErrorItem && last.lexeme == self.cur as u32 {
                return;
            }
        }
        let id = self.intern_message(msg);
        self.push_back(ProdKind::ErrorItem, id, self.cur as u32);
    }

    pub fn set_custom_edge_token_binders(&mut self, m: Marker, left: Option<Binder>, right: Option<Binder>) {
        let md = &mut self.markers[m.0 as usize];
        if let Some(l) = left {
            md.left = l;
        }
        if let Some(r) = right {
            md.right = r;
        }
    }

    // ---------------------------------------------------------------- tree construction

    /// Build the tree. The parser must have opened a root marker first and closed it last.
    pub fn finish(self) -> SyntaxTree {
        let text = self.text;
        let mut s = Scratch::default();
        self.finish_into(&mut s);
        SyntaxTree::from_columns(text.to_owned(), &mut s.columns)
    }

    /// [`Builder::finish`] into `s.columns`, giving the builder's buffers back to `s`.
    pub(crate) fn finish_into(mut self, s: &mut Scratch) {
        assert!(self.head != NIL && self.head != self.tail, "root marker missing");
        let n_lex = self.kinds.len() as u32;
        // Root covers everything.
        self.prods[self.head as usize].lexeme = 0;
        self.prods[self.tail as usize].lexeme = n_lex;
        self.balance_white_spaces();
        self.build_tree(s);
        let b = self;
        s.tokens = Tokens { kinds: b.kinds, starts: b.starts };
        (s.orig_kinds, s.prods, s.markers, s.messages) = (b.orig_kinds, b.prods, b.markers, b.messages);
        (s.newlines_enabled, s.join_complex, s.eof_limits, s.lazy_frames) = (b.newlines_enabled, b.join_complex, b.eof_limits, b.lazy_frames);
        (s.soft_keywords, s.brace_match, s.next_brace) = (b.soft_keywords, b.brace_match, b.next_brace);
    }

    fn binder_of(&self, p: &Prod) -> Binder {
        match p.kind {
            ProdKind::Start => self.markers[p.id as usize].left,
            ProdKind::Done => self.markers[p.id as usize].right,
            ProdKind::ErrorItem => Binder::DefaultRight,
        }
    }

    fn balance_white_spaces(&mut self) {
        let n_lex = self.kinds.len();
        let mut last_index = 0usize;
        let mut prev = self.head as usize;
        let mut i = self.prods[prev].next as usize;
        while i != self.tail as usize {
            let item = self.prods[i];
            let prev_lex = self.prods[prev].lexeme as usize;
            let mut ws_start = (item.lexeme as usize).max(last_index);
            while ws_start > prev_lex && self.kinds[ws_start - 1].is_trivia() {
                ws_start -= 1;
            }
            let mut ws_end = item.lexeme as usize;
            while ws_end < n_lex && self.kinds[ws_end].is_trivia() {
                ws_end += 1;
            }
            let mut new_lex = item.lexeme as usize;
            if ws_start != ws_end {
                let text = self.text;
                let starts = &self.starts;
                let getter = |k: usize| -> &'t str {
                    let j = ws_start + k;
                    &text[starts[j] as usize..starts[j + 1] as usize]
                };
                let binder = self.binder_of(&item);
                new_lex = ws_start + binder.edge(&self.kinds[ws_start..ws_end], &getter);
            } else if (item.lexeme as usize) < ws_start {
                new_lex = ws_start;
            }
            self.prods[i].lexeme = new_lex as u32;
            last_index = new_lex;
            prev = i;
            i = item.next as usize;
        }
    }

    /// Writes the nodes into `s.columns` in preorder.
    fn build_tree(&self, s: &mut Scratch) {
        let n_lex = self.kinds.len();
        let cols = &mut s.columns;
        cols.clear();
        cols.reserve(self.prods.len() + n_lex);
        let stack = &mut s.stack;
        stack.clear();
        let mut lex = 0usize;
        let starts = &self.starts;
        let parent = |stack: &Vec<u32>| *stack.last().unwrap_or(&u32::MAX);

        // `PsiBuilderImpl.insertLeaves` skips zero-length tokens (e.g. `DANGLING_NEWLINE`).
        let push_token = |cols: &mut Columns, stack: &Vec<u32>, kind: SyntaxKind, a: u32, b: u32| {
            if a != b {
                cols.open(kind, a, parent(stack));
            }
        };

        // `prepareLightTree` drops an error item at the same (balanced) lexeme as the previous one.
        let mut last_error_index = usize::MAX;
        // Saved `last_error_index` of enclosing builders while inside lazily reparsed elements.
        let lazy_error_index_stack = &mut s.lazy_error_index_stack;
        lazy_error_index_stack.clear();
        let mut i = self.head;
        let prods = &self.prods;
        while i != NIL {
            let p = prods[i as usize];
            let target = p.lexeme as usize;
            while lex < target {
                push_token(cols, stack, self.kinds[lex], starts[lex], starts[lex + 1]);
                lex += 1;
            }
            match p.kind {
                ProdKind::Start => {
                    let md = &self.markers[p.id as usize];
                    if md.collapsed {
                        // Find matching done and emit a single leaf.
                        let mut j = p.next;
                        while !(prods[j as usize].kind == ProdKind::Done && prods[j as usize].id == p.id) {
                            j = prods[j as usize].next;
                        }
                        let end_lex = (prods[j as usize].lexeme as usize).max(lex);
                        push_token(cols, stack, md.kind, starts[lex], starts[end_lex]);
                        lex = end_lex;
                        i = prods[j as usize].next;
                        continue;
                    }
                    let idx = cols.open(md.kind, starts[lex.min(n_lex)], parent(stack));
                    if let Some(m) = md.message {
                        cols.error(idx, self.messages[m as usize].clone());
                    }
                    if md.lazy_root {
                        lazy_error_index_stack.push((p.id, last_error_index));
                        last_error_index = usize::MAX;
                    }
                    stack.push(idx);
                }
                ProdKind::Done => {
                    if lazy_error_index_stack.last().is_some_and(|&(id, _)| id == p.id) {
                        last_error_index = lazy_error_index_stack.pop().unwrap().1;
                    }
                    cols.close(stack.pop().expect("unbalanced done"));
                }
                ProdKind::ErrorItem if target == last_error_index => {}
                ProdKind::ErrorItem => {
                    last_error_index = target;
                    let idx = cols.open(ERROR_ELEMENT, starts[lex.min(n_lex)], parent(stack));
                    cols.error(idx, self.messages[p.id as usize].clone());
                }
            }
            i = p.next;
        }
        debug_assert!(stack.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::Builder;
    use crate::kind::SyntaxKind::BLOCK;
    use crate::lexer::tokenize;

    /// A pop inside a lazy-reparse region without a limit of its own leaves the limits of the
    /// enclosing builder alone (the region's builder has an empty stack of its own).
    #[test]
    fn pop_in_lazy_region_keeps_enclosing_eof_limit() {
        let text = "a b";
        let mut b = Builder::new(text, tokenize(text));
        b.push_eof_limit(0);
        assert!(b.eof());
        let here = b.current_lexeme();
        b.enter_lazy(here);
        let m = b.mark();
        b.pop_eof_limit();
        b.done(m, BLOCK);
        b.exit_lazy();
        assert!(b.eof(), "the enclosing limit still truncates the builder");
        b.pop_eof_limit();
        assert!(!b.eof());
    }
}
