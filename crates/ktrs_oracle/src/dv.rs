//! Value formatting of the AST dump (`ktrs-oracle ast`), shared with go/internal/oracle/astdump.go:
//! `<node> <Type.accessor> <value>` per line; values: true/false, node ids, `-` for None,
//! `[a,b]` for sequences, `<len>:<text>` for strings, the variant name for kinds and enums.

use ktrs_syntax::ast::*;
use ktrs_syntax::{NodeId, SyntaxKind};

pub struct Out(pub String);

impl Out {
    pub fn line<V: Dv>(&mut self, node: u32, name: &str, v: V) {
        use std::fmt::Write;
        let _ = write!(self.0, "{node} {name} ");
        v.dv(&mut self.0);
        self.0.push('\n');
    }
}

pub trait Dv {
    fn dv(&self, s: &mut String);
}

impl Dv for bool {
    fn dv(&self, s: &mut String) {
        s.push_str(if *self { "true" } else { "false" });
    }
}
impl Dv for NodeId {
    fn dv(&self, s: &mut String) {
        s.push_str(&self.0.to_string());
    }
}
impl Dv for &str {
    fn dv(&self, s: &mut String) {
        s.push_str(&format!("{}:{}", self.len(), self));
    }
}
impl Dv for String {
    fn dv(&self, s: &mut String) {
        self.as_str().dv(s)
    }
}
impl Dv for SyntaxKind {
    fn dv(&self, s: &mut String) {
        s.push_str(&format!("{self:?}"));
    }
}
impl<T: Dv> Dv for Option<T> {
    fn dv(&self, s: &mut String) {
        match self {
            Some(v) => v.dv(s),
            None => s.push('-'),
        }
    }
}
impl<T: Dv> Dv for Vec<T> {
    fn dv(&self, s: &mut String) {
        s.push('[');
        for (i, v) in self.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            v.dv(s);
        }
        s.push(']');
    }
}
macro_rules! dv_debug {
    ($($t:ty),*) => {$(impl Dv for $t {
        fn dv(&self, s: &mut String) {
            s.push_str(&format!("{self:?}"));
        }
    })*};
}
dv_debug!(Variance, AnnotationUseSiteTarget, KtProjectionKind);

impl Dv for KtWhenCondition {
    fn dv(&self, s: &mut String) {
        self.node().dv(s)
    }
}
impl Dv for KtTypeElement {
    fn dv(&self, s: &mut String) {
        self.node().dv(s)
    }
}
impl Dv for KtDeclarationOrCompanionBlock {
    fn dv(&self, s: &mut String) {
        match self {
            KtDeclarationOrCompanionBlock::Declaration(d) => d.0.dv(s),
            KtDeclarationOrCompanionBlock::CompanionBlock(c) => c.0.dv(s),
        }
    }
}
/// `ast_node!` types print their node id (ast_dump.rs lists them all).
#[macro_export]
macro_rules! dv_node {
    ($($t:ty),*) => {$(impl $crate::dv::Dv for $t {
        fn dv(&self, s: &mut String) {
            self.0.dv(s)
        }
    })*};
}
