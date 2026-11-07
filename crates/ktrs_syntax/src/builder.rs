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
use crate::lexer::Tokens;
use crate::tree::{Node, SyntaxTree};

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

#[derive(Clone, Copy, Debug)]
struct Prod {
    kind: ProdKind,
    /// Marker id (Start/Done) or message id (ErrorItem).
    id: u32,
    lexeme: u32,
}

#[derive(Clone, Debug)]
struct MarkerData {
    kind: SyntaxKind,
    left: Binder,
    right: Binder,
    collapsed: bool,
    message: Option<u32>,
    lexeme: u32,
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
    markers: Vec<MarkerData>,
    messages: Vec<Cow<'static, str>>,
    newlines_enabled: Vec<bool>,
    join_complex: Vec<bool>,
    /// Offsets beyond which the truncated builder reports EOF (stack; innermost last).
    eof_limits: Vec<u32>,
    /// Effective lexeme count: the end of the current lazy-reparse region (see `enter_lazy`).
    end: usize,
    /// Token kinds as produced by the lexer (before any soft keyword remapping).
    orig_kinds: Vec<SyntaxKind>,
    lazy_frames: Vec<LazyFrame>,
}

struct LazyFrame {
    end: usize,
    eof_limits: Vec<u32>,
    /// Index in `prods` of the region's root marker start.
    first_prod: usize,
}

const COMPLEX_TOKENS: TokenSet = TokenSet::new(&[SAFE_ACCESS, ERROR_SAFE_ACCESS, ELVIS, EXCLEXCL]);

impl<'t> Builder<'t> {
    pub fn new(text: &'t str, tokens: Tokens) -> Self {
        let end = tokens.kinds.len();
        let orig_kinds = tokens.kinds.clone();
        let mut b = Builder {
            text,
            kinds: tokens.kinds,
            starts: tokens.starts,
            cur: 0,
            prods: Vec::with_capacity(1024),
            markers: Vec::with_capacity(1024),
            messages: Vec::new(),
            newlines_enabled: vec![true],
            join_complex: vec![true],
            eof_limits: Vec::new(),
            end,
            orig_kinds,
            lazy_frames: Vec::new(),
        };
        b.skip_ws();
        b
    }

    #[inline]
    fn skip_ws(&mut self) {
        while self.cur < self.end && self.kinds[self.cur].is_trivia() {
            self.cur += 1;
        }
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
        if self.raw_eof() {
            return true;
        }
        match self.eof_limits.last() {
            Some(&lim) => self.current_offset() >= lim,
            None => false,
        }
    }

    #[inline]
    fn joining(&self) -> bool {
        *self.join_complex.last().unwrap()
    }

    /// `getTokenType()` with complex token joining; `EOF` at end.
    #[inline]
    pub fn tt(&self) -> SyntaxKind {
        if self.eof() {
            return EOF;
        }
        let raw = self.kinds[self.cur];
        if !self.joining() {
            return raw;
        }
        self.joined(raw, self.cur as isize + 1)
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
        if self.eof_limits.last().is_some() {
            // Truncated builder semantics.
            if self.eof() {
                return EOF;
            }
            let raw = self.raw_lookahead_steps(steps);
            if self.raw_token_type_start(raw as isize) >= *self.eof_limits.last().unwrap() {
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
    }
    pub fn disable_joining_complex_tokens(&mut self) {
        self.join_complex.push(false);
    }
    pub fn restore_joining_complex_tokens_state(&mut self) {
        self.join_complex.pop();
    }

    /// Emulates IntelliJ's lazy reparse of a collapsed `BLOCK`/`LAMBDA_EXPRESSION`: the region
    /// starting at the current token and ending before raw lexeme `end` is parsed as if it were a
    /// separate file (fresh lexer token kinds, no truncation, joining enabled, EOF at `end`).
    pub fn enter_lazy(&mut self, end: usize) {
        debug_assert!(end <= self.end && self.cur <= end);
        self.kinds[self.cur..end].copy_from_slice(&self.orig_kinds[self.cur..end]);
        let eof_limits = std::mem::take(&mut self.eof_limits);
        self.lazy_frames.push(LazyFrame { end: self.end, eof_limits, first_prod: self.prods.len() });
        self.end = end;
        self.join_complex.push(true);
        self.newlines_enabled.push(true);
    }

    /// Leaves the region entered by `enter_lazy`. Tokens the reparse left unconsumed are
    /// included in the region's root node (the last `done` marker), like `PsiBuilderImpl` does.
    pub fn exit_lazy(&mut self) {
        if self.cur < self.end {
            let last = self.prods.last_mut().expect("lazy region produced no nodes");
            debug_assert_eq!(last.kind, ProdKind::Done);
            last.lexeme = self.end as u32;
            self.cur = self.end;
        }
        let frame = self.lazy_frames.pop().expect("unbalanced exit_lazy");
        let root = self.prods[frame.first_prod];
        debug_assert_eq!(root.kind, ProdKind::Start);
        self.markers[root.id as usize].lazy_root = true;
        self.end = frame.end;
        self.eof_limits = frame.eof_limits;
        self.join_complex.pop();
        self.newlines_enabled.pop();
        self.skip_ws();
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
    }
    pub fn pop_eof_limit(&mut self) {
        self.eof_limits.pop();
    }

    // ---------------------------------------------------------------- markers

    pub fn mark(&mut self) -> Marker {
        let id = self.markers.len() as u32;
        self.markers.push(MarkerData {
            kind: ERROR_ELEMENT,
            left: Binder::DefaultLeft,
            right: Binder::DefaultRight,
            collapsed: false,
            message: None,
            lexeme: self.cur as u32,
            lazy_root: false,
        });
        self.prods.push(Prod { kind: ProdKind::Start, id, lexeme: self.cur as u32 });
        Marker(id)
    }

    fn index_of_start(&self, m: Marker) -> usize {
        let pos = self.prods.iter().rposition(|p| p.kind == ProdKind::Start && p.id == m.0);
        pos.unwrap_or_else(|| panic!("marker {:?} is not in the production list", m))
    }

    pub fn done(&mut self, m: Marker, kind: SyntaxKind) {
        self.markers[m.0 as usize].kind = kind;
        self.bind_empty_left_bound(m, self.cur);
        self.prods.push(Prod { kind: ProdKind::Done, id: m.0, lexeme: self.cur as u32 });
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
        let idx = self.index_of_start(m);
        self.prods.remove(idx);
    }

    pub fn rollback_to(&mut self, m: Marker) {
        let idx = self.index_of_start(m);
        self.cur = self.markers[m.0 as usize].lexeme as usize;
        self.prods.truncate(idx);
    }

    pub fn precede(&mut self, m: Marker) -> Marker {
        let idx = self.index_of_start(m);
        let lexeme = self.markers[m.0 as usize].lexeme;
        let id = self.markers.len() as u32;
        self.markers.push(MarkerData {
            kind: ERROR_ELEMENT,
            left: Binder::DefaultLeft,
            right: Binder::DefaultRight,
            collapsed: false,
            message: None,
            lexeme,
            lazy_root: false,
        });
        self.prods.insert(idx, Prod { kind: ProdKind::Start, id, lexeme });
        Marker(id)
    }

    pub fn done_before(&mut self, m: Marker, kind: SyntaxKind, before: Marker) {
        self.markers[m.0 as usize].kind = kind;
        let idx = self.index_of_start(before);
        let lexeme = self.markers[before.0 as usize].lexeme;
        self.bind_empty_left_bound(m, lexeme as usize);
        self.prods.insert(idx, Prod { kind: ProdKind::Done, id: m.0, lexeme });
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
        if let Some(last) = self.prods.last() {
            if last.kind == ProdKind::ErrorItem && last.lexeme == self.cur as u32 {
                return;
            }
        }
        let id = self.intern_message(msg);
        self.prods.push(Prod { kind: ProdKind::ErrorItem, id, lexeme: self.cur as u32 });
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
    pub fn finish(mut self) -> SyntaxTree {
        assert!(self.prods.len() >= 2, "root marker missing");
        let n_lex = self.kinds.len() as u32;
        // Root covers everything.
        self.prods[0].lexeme = 0;
        let last = self.prods.len() - 1;
        self.prods[last].lexeme = n_lex;
        self.balance_white_spaces();
        self.build_tree()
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
        let size = self.prods.len();
        let mut tok_buf: Vec<SyntaxKind> = Vec::new();
        for i in 1..size - 1 {
            let item = self.prods[i];
            let prev_lex = self.prods[i - 1].lexeme as usize;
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
                tok_buf.clear();
                tok_buf.extend_from_slice(&self.kinds[ws_start..ws_end]);
                let text = self.text;
                let starts = &self.starts;
                let getter = |k: usize| -> &'t str {
                    let j = ws_start + k;
                    &text[starts[j] as usize..starts[j + 1] as usize]
                };
                let binder = self.binder_of(&item);
                new_lex = ws_start + binder.edge(&tok_buf, &getter);
            } else if (item.lexeme as usize) < ws_start {
                new_lex = ws_start;
            }
            self.prods[i].lexeme = new_lex as u32;
            last_index = new_lex;
        }
    }

    fn build_tree(self) -> SyntaxTree {
        let n_lex = self.kinds.len();
        let mut nodes: Vec<Node> = Vec::with_capacity(self.prods.len() + n_lex);
        let mut errors: Vec<(u32, Cow<'static, str>)> = Vec::new();
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        let mut lex = 0usize;
        let starts = &self.starts;

        // `PsiBuilderImpl.insertLeaves` skips zero-length tokens (e.g. `DANGLING_NEWLINE`).
        let push_token = |nodes: &mut Vec<Node>, stack: &Vec<u32>, kind: SyntaxKind, a: u32, b: u32| {
            if a == b {
                return;
            }
            let idx = nodes.len() as u32;
            nodes.push(Node { kind, start: a, end: b, parent: *stack.last().unwrap_or(&u32::MAX), subtree_end: idx + 1 });
        };

        // `prepareLightTree` drops an error item at the same (balanced) lexeme as the previous one.
        let mut last_error_index = usize::MAX;
        // Saved `last_error_index` of enclosing builders while inside lazily reparsed elements.
        let mut lazy_error_index_stack: Vec<(u32, usize)> = Vec::new();
        let mut i = 0usize;
        let prods = &self.prods;
        while i < prods.len() {
            let p = prods[i];
            let target = p.lexeme as usize;
            while lex < target {
                push_token(&mut nodes, &stack, self.kinds[lex], starts[lex], starts[lex + 1]);
                lex += 1;
            }
            match p.kind {
                ProdKind::Start => {
                    let md = &self.markers[p.id as usize];
                    if md.collapsed {
                        // Find matching done and emit a single leaf.
                        let mut j = i + 1;
                        while !(prods[j].kind == ProdKind::Done && prods[j].id == p.id) {
                            j += 1;
                        }
                        let end_lex = (prods[j].lexeme as usize).max(lex);
                        push_token(&mut nodes, &stack, md.kind, starts[lex], starts[end_lex]);
                        lex = end_lex;
                        i = j + 1;
                        continue;
                    }
                    let idx = nodes.len() as u32;
                    let a = starts[lex.min(n_lex)];
                    nodes.push(Node { kind: md.kind, start: a, end: a, parent: *stack.last().unwrap_or(&u32::MAX), subtree_end: 0 });
                    if let Some(m) = md.message {
                        errors.push((idx, self.messages[m as usize].clone()));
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
                    let idx = stack.pop().expect("unbalanced done");
                    let end = nodes.len() as u32;
                    let node = &mut nodes[idx as usize];
                    node.subtree_end = end;
                    node.end = starts[lex.min(n_lex)];
                }
                ProdKind::ErrorItem if target == last_error_index => {}
                ProdKind::ErrorItem => {
                    last_error_index = target;
                    let idx = nodes.len() as u32;
                    let a = starts[lex.min(n_lex)];
                    nodes.push(Node { kind: ERROR_ELEMENT, start: a, end: a, parent: *stack.last().unwrap_or(&u32::MAX), subtree_end: idx + 1 });
                    errors.push((idx, self.messages[p.id as usize].clone()));
                }
            }
            i += 1;
        }
        debug_assert!(stack.is_empty());
        SyntaxTree::new(self.text.to_owned(), nodes, errors)
    }
}
