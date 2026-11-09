//! ktrs headers omit the members compiler plugins generate (kotlinx-serialization's
//! `$serializer`, `serializer()`, generated companions, synthetic constructors). A header must
//! then not depend on them: a declaration type inferred from, or a signature naming, a
//! plugin-generated declaration is an error instead of a silently different header.

use ktrs_sema::hir::{DeclKind, ExprKind, Reference, ResolvedSymbol};
use ktrs_sema::symbols::{CallableSymbol, Origin};
use ktrs_sema::types::{TypeId, TypeKind};

use super::Emitter;

impl Emitter<'_> {
    /// Fails when a body resolved for this declaration's header (inferred types, delegates)
    /// refers to a plugin-generated declaration.
    pub(super) fn reject_plugin_dependencies(&self, c: CallableSymbol) -> Result<(), String> {
        let Origin::Source { file, decl, .. } = c.data().origin else { return Ok(()) };
        let hir = self.phase.r.hir_file(file);
        let mut codes = Vec::new();
        match &hir.decl(decl).kind {
            DeclKind::Function(f) => codes.extend(f.body),
            DeclKind::Property(p) => {
                codes.extend(p.initializer);
                codes.extend(p.delegate);
                for accessor in [p.getter, p.setter].into_iter().flatten() {
                    if let DeclKind::PropertyAccessor(a) = &hir.decl(accessor).kind {
                        codes.extend(a.body);
                    }
                }
            }
            _ => {}
        }
        for code in codes {
            let Some(resolved) = self.phase.resolved(file, code.body) else { continue };
            for expr in &resolved.arena.exprs {
                let callee = match &expr.kind {
                    ExprKind::QualifiedAccess { callee, .. }
                    | ExprKind::Call { callee, .. }
                    | ExprKind::CallableReference { callee, .. }
                    | ExprKind::ComponentCall { callee, .. }
                    | ExprKind::DelegatedConstructorCall { callee, .. } => Some(callee),
                    _ => None,
                };
                if let Some(Reference::ResolvedNamed { symbol, name, .. }) = callee {
                    let origin = match symbol {
                        ResolvedSymbol::Callable(s) => Some(s.data().origin),
                        ResolvedSymbol::Class(s) => Some(s.data().origin),
                        ResolvedSymbol::TypeParameter(_) => None,
                    };
                    if matches!(origin, Some(Origin::Plugin { .. })) {
                        return Err(plugin_error(name.as_str()));
                    }
                }
                if let Some(ty) = expr.ty {
                    self.reject_plugin_type(ty)?;
                }
            }
        }
        Ok(())
    }

    /// Fails for a type naming a plugin-generated class (e.g. a generated companion).
    pub(super) fn reject_plugin_type(&self, t: TypeId) -> Result<(), String> {
        match t.kind() {
            TypeKind::Class { class, args, .. } => {
                if self.phase.r.class_like(self.session, *class).is_some_and(|c| matches!(c.data().origin, Origin::Plugin { .. })) {
                    return Err(plugin_error(&class.as_string()));
                }
                for arg in args {
                    if let Some(t) = arg.type_or_none() {
                        self.reject_plugin_type(t)?;
                    }
                }
                Ok(())
            }
            TypeKind::Flexible { lower, upper } => {
                self.reject_plugin_type(*lower)?;
                self.reject_plugin_type(*upper)
            }
            TypeKind::DefinitelyNotNull { original } => self.reject_plugin_type(*original),
            _ => Ok(()),
        }
    }
}

fn plugin_error(name: &str) -> String {
    format!(
        "depends on `{name}`, which a compiler plugin (kotlinx-serialization) generates; experimental headers omit \
         plugin-generated declarations, so this header cannot be emitted (declare the type explicitly)"
    )
}
