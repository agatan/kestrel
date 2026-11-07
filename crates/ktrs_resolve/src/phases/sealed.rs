//! SEALED_CLASS_INHERITORS phase.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/
//! FirSealedClassInheritorsProcessor.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; inheritors of `expect` sealed classes from common modules (multiplatform) are not
//! collected.

use indexmap::IndexSet;
use rustc_hash::FxHashMap;

use ktrs_sema::hir::{DeclId, DeclKind, HirFile, Modality};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{ClassLikeKind, ClassSymbol, SessionId};

use crate::session::Resolver;
use crate::source_provider::{DeclSymbol, FileSymbols};

type Inheritors = FxHashMap<ClassSymbol, IndexSet<ClassId>>;

/// `InheritorsCollector` over the files of a session, then `InheritorsTransformer`.
pub fn resolve_session(r: &Resolver, session: SessionId) {
    let s = r.session(session);
    let mut map: Inheritors = FxHashMap::default();
    let mut sealed_order: Vec<ClassSymbol> = Vec::new();
    for (file, syms) in s.sources.files.iter().zip(&s.sources.file_symbols) {
        for &d in &file.declarations {
            visit(r, session, file, syms, d, &mut map, &mut sealed_order);
        }
    }
    for c in sealed_order {
        let inheritors: Box<[ClassId]> = map.remove(&c).map(|v| v.into_iter().collect()).unwrap_or_default();
        c.data().sealed_inheritors.set(inheritors).expect("sealed inheritors set twice");
    }
}

fn visit(r: &Resolver, session: SessionId, file: &HirFile, syms: &FileSymbols, d: DeclId, map: &mut Inheritors, sealed_order: &mut Vec<ClassSymbol>) {
    let DeclKind::Class(c) = &file.decl(d).kind else { return };
    for &m in &c.declarations {
        visit(r, session, file, syms, m, map, sealed_order);
    }
    let Some(DeclSymbol::Class(sym)) = syms.get(d) else { return };
    if r.modality(sym) == Modality::Sealed {
        map.entry(sym).or_default();
        sealed_order.push(sym);
    }
    for t in r.supertypes(sym) {
        let Some(parent) = extract_class(r, session, *t) else { continue };
        if r.modality(parent) != Modality::Sealed {
            continue;
        }
        // Inheritors of a sealed class are allowed only in the same package.
        if parent.class_id().package() != sym.class_id().package() {
            continue;
        }
        map.entry(parent).or_default().insert(sym.class_id());
    }
}

/// `extractClassFromTypeRef`.
fn extract_class(r: &Resolver, session: SessionId, t: ktrs_sema::types::TypeId) -> Option<ClassSymbol> {
    let sym = r.class_like(session, t.class_id()?)?;
    match sym.data().like {
        ClassLikeKind::Class(_) => Some(sym),
        ClassLikeKind::TypeAlias => extract_class(r, session, r.alias_expansion(sym)?),
        ClassLikeKind::AnonymousObject => None,
    }
}
