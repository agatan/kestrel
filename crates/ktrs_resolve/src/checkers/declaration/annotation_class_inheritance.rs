//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirAnnotationClassInheritanceChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; `forEachSupertypeWithInheritor(deep = true)` is a depth-first walk that visits each
//! class once.

use ktrs_sema::hir::{ClassKind, DeclKind, Source};
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter};
use crate::checkers::helpers::class_symbol;

/// `FirAnnotationClassInheritanceChecker`: an annotation class among the supertypes, reported on
/// the supertype ref when it is immediate and on the class when it is inherited (a Java class
/// implementing an annotation interface).
pub fn annotation_class_inheritance_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(k) | DeclKind::AnonymousObject(k)) = &d.decl.kind else { return };
    let Some(class) = d.class() else { return };
    let Some(supertypes) = class.data().supertypes.get() else { return };
    // `originatingImmediateSupertypeSource`.
    let mut originating: Vec<(ClassSymbol, Option<Source>)> = Vec::new();
    if supertypes.len() == k.super_types.len() {
        for (t, r) in supertypes.iter().zip(&k.super_types) {
            if let Some(s) = class_symbol(ctx, *t) {
                if !originating.iter().any(|(c, _)| *c == s) {
                    originating.push((s, Some(d.arena.type_ref(*r).source)));
                }
            }
        }
    }
    let mut visited: Vec<ClassSymbol> = vec![class];
    let mut stack: Vec<ClassSymbol> = vec![class];
    while let Some(inheritor) = stack.pop() {
        let Some(supertypes) = inheritor.data().supertypes.get() else { continue };
        let mut next = Vec::new();
        for t in supertypes.iter() {
            let Some(superclass) = class_symbol(ctx, *t) else { continue };
            if visited.contains(&superclass) {
                continue;
            }
            visited.push(superclass);
            next.push(superclass);
            if !originating.iter().any(|(c, _)| *c == superclass) {
                let source = originating.iter().find(|(c, _)| *c == inheritor).and_then(|(_, s)| *s);
                originating.push((superclass, source));
            }
            if !matches!(superclass.data().like, ClassLikeKind::Class(_)) || ctx.r.class_kind(superclass) != Some(ClassKind::AnnotationClass) {
                continue;
            }
            let source = if inheritor == class { originating.iter().find(|(c, _)| *c == superclass).and_then(|(_, s)| *s) } else { Some(d.decl.source) };
            if let Some(source) = source {
                reporter.report_deprecation(source, "EXTENDING_AN_ANNOTATION_CLASS", vec![crate::checkers::symbol_renderer::class(ctx.r, ctx.session, superclass).to_string()], ctx.language());
            }
        }
        // Depth first, in declaration order.
        stack.extend(next.into_iter().rev());
    }
}
