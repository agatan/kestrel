//! JVM bridge signatures for source function overrides. The member scope remains the source
//! of truth for override relationships; matching method names/arity alone is insufficient.
use std::collections::BTreeSet;

use ktrs_jvm::classfile::access;
use ktrs_jvm::classfile::writer::{ClassWriter, MethodWriter};
use ktrs_sema::hir::{DeclId, DeclKind};
use ktrs_sema::symbols::{CallableKind, ClassSymbol};

use crate::member_scopes::{
    prewarm, process_all_overridden, unwrap_fake_overrides, OverriddenKind, ProcessorAction,
};
use crate::source_provider::DeclSymbol;

use super::Emitter;

pub(super) fn emit(
    emitter: &Emitter<'_>,
    class: ClassSymbol,
    declaration: DeclId,
    writer: &mut ClassWriter,
) -> Result<(), String> {
    let DeclKind::Class(source) = &emitter.file.decl(declaration).kind else {
        return Err("bridge owner is not a class declaration".into());
    };
    let scope = emitter
        .phase
        .scope_session(emitter.session)
        .unsubstituted_scope(class);
    let mut existing: BTreeSet<_> = writer
        .methods
        .iter()
        .map(|method| (method.name.clone(), method.descriptor.clone()))
        .collect();
    let mut bridges = Vec::new();
    for &member in &source.declarations {
        let Some(DeclSymbol::Callable(function)) = emitter.symbols.get(member) else {
            continue;
        };
        if function.kind() != CallableKind::Function {
            continue;
        }
        let (implementation, _) = emitter.method(function, false, false)?;
        // Private declarations do not override inherited JVM declarations; static declarations
        // do not participate in virtual dispatch.
        if implementation.access_flags & (access::PRIVATE | access::STATIC) != 0 {
            continue;
        }
        prewarm(scope, OverriddenKind::Function, function.name());
        let mut overridden = Vec::new();
        process_all_overridden(scope, OverriddenKind::Function, function, &mut |base| {
            let original = unwrap_fake_overrides(base);
            if !overridden.contains(&original) {
                overridden.push(original);
            }
            ProcessorAction::Next
        });
        for base in overridden {
            // Substitution scopes expose String for Sink<String>. JVM dispatch still uses the
            // original Sink<T> declaration's Object descriptor, which is why it is unwrapped.
            let (erased, _) = emitter.method(base, false, false)?;
            if erased.access_flags & (access::PRIVATE | access::STATIC) != 0 {
                continue;
            }
            let key = (erased.name.clone(), erased.descriptor.clone());
            if existing.insert(key) {
                bridges.push(MethodWriter::new(
                    erased.name,
                    erased.descriptor,
                    (implementation.access_flags & (access::PUBLIC | access::PROTECTED))
                        | access::BRIDGE
                        | access::SYNTHETIC,
                ));
            }
        }
    }
    // Scope iteration may follow hash sets; class-file output must remain deterministic.
    bridges.sort_by(|a, b| (&a.name, &a.descriptor).cmp(&(&b.name, &b.descriptor)));
    writer.methods.extend(bridges);
    Ok(())
}
