//! JVM bridge signatures for source function overrides. The member scope remains the source
//! of truth for override relationships; matching method names/arity alone is insufficient.
use std::collections::BTreeSet;

use ktrs_jvm::classfile::access;
use ktrs_jvm::classfile::writer::{ClassWriter, MethodWriter};
use ktrs_sema::hir::{ClassKind, DeclId, DeclKind, Visibility};
use ktrs_sema::symbols::{status_flags, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, Status};

use crate::library::extras::ReturnValueStatus;

use crate::member_scopes::{
    is_intersection_override, is_substitution_override, prewarm, process_all_overridden, unwrap_fake_overrides,
    OverriddenKind, ProcessorAction,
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
    // Members of (effectively) private classes have no JVM methods, so no bridges either.
    if emitter.effectively_private(class) {
        return Ok(());
    }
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
            if in_private_class(emitter, base) {
                continue;
            }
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
    // Property getters (and setters) overriding a generic declaration get erased bridges too.
    for &member in &source.declarations {
        let Some(DeclSymbol::Callable(property)) = emitter.symbols.get(member) else { continue };
        if property.kind() != CallableKind::Property {
            continue;
        }
        let Some(status) = property.data().status.get() else { continue };
        if matches!(status.visibility, Visibility::Private | Visibility::PrivateToThis) || status.has(status_flags::CONST) {
            continue;
        }
        if property.data().annotations.get().is_some_and(|a| super::has_annotation(a, "kotlin/jvm/JvmField")) {
            continue;
        }
        let name = property.name();
        let text = name.as_str();
        let getter = if text.starts_with("is") && text.as_bytes().get(2).is_some_and(|c| c.is_ascii_uppercase()) {
            text.to_string()
        } else {
            format!("get{}", super::capitalize(text))
        };
        let own = super::descriptor(emitter.jvm_top(crate::body::implicit::return_type(emitter.phase, property)), false, false)?;
        prewarm(scope, OverriddenKind::Property, name);
        let mut overridden = Vec::new();
        process_all_overridden(scope, OverriddenKind::Property, property, &mut |base| {
            let original = unwrap_fake_overrides(base);
            if !overridden.contains(&original) {
                overridden.push(original);
            }
            ProcessorAction::Next
        });
        for base in overridden {
            if base.data().signature.get().is_some_and(|s| s.receiver.is_some()) || in_private_class(emitter, base) {
                continue;
            }
            let erased = super::descriptor(emitter.jvm_top(crate::body::implicit::return_type(emitter.phase, base)), false, false)?;
            if erased == own {
                continue;
            }
            let key = (getter.clone(), format!("(){erased}"));
            if existing.insert(key.clone()) {
                bridges.push(MethodWriter::new(key.0, key.1, access::PUBLIC | access::BRIDGE | access::SYNTHETIC));
            }
        }
    }
    // Scope iteration may follow hash sets; class-file output must remain deterministic.
    bridges.sort_by(|a, b| (&a.name, &a.descriptor).cmp(&(&b.name, &b.descriptor)));
    writer.methods.extend(bridges);
    Ok(())
}

/// Non-abstract members of Kotlin source interfaces that `class` inherits without overriding,
/// as JVM methods with the descriptors seen from `class` (substituted). Classes get
/// delegating copies and subinterfaces get DefaultImpls copies of them (compatibility mode).
pub(super) fn inherited_defaults(emitter: &Emitter<'_>, class: ClassSymbol) -> Result<Vec<MethodWriter>, String> {
    if emitter.effectively_private(class) {
        return Ok(Vec::new());
    }
    let scope = emitter.phase.scope_session(emitter.session).unsubstituted_scope(class);
    let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
    names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    let mut candidates = Vec::new();
    for name in names {
        prewarm(scope, OverriddenKind::Function, name);
        scope.process_functions_by_name(name, &mut |s| candidates.push(s));
        prewarm(scope, OverriddenKind::Property, name);
        scope.process_properties_by_name(name, &mut |s| candidates.push(s));
    }
    let mut out = Vec::new();
    for symbol in candidates {
        if symbol.data().dispatch_class == Some(class.class_id()) && !is_substitution_override(symbol) {
            continue; // declared here
        }
        if is_intersection_override(symbol) {
            continue; // conflicting inherited implementations must be overridden explicitly
        }
        let original = unwrap_fake_overrides(symbol);
        let Some(owner) = original.data().dispatch_class.and_then(|id| emitter.phase.r.class_like(emitter.session, id)) else {
            continue;
        };
        if owner.data().like != ClassLikeKind::Class(ClassKind::Interface) || !matches!(owner.data().origin, Origin::Source { .. }) {
            continue;
        }
        // Members of (effectively) private classes have no JVM methods in header mode.
        if in_private_class(emitter, original) {
            continue;
        }
        // A superclass that already inherits the default provides the delegating method.
        if inherited_by_superclass(emitter, class, symbol.name(), original) {
            continue;
        }
        let Some(status) = original.data().status.get() else { continue };
        if matches!(status.visibility, Visibility::Private | Visibility::PrivateToThis) {
            continue;
        }
        match symbol.kind() {
            CallableKind::Function if has_body(emitter, original) => {
                let (mut method, _) = emitter.method(symbol, false, false)?;
                method.access_flags &= !(access::ABSTRACT | access::FINAL);
                out.push(method);
            }
            CallableKind::Property => {
                let Some(accessors) = original.data().accessors.get() else { continue };
                let ty = crate::body::implicit::return_type(emitter.phase, symbol);
                let receiver = symbol.data().signature.get().and_then(|s| s.receiver);
                let prefix = receiver.map(|r| super::descriptor(emitter.jvm_top(r), false, false)).transpose()?.unwrap_or_default();
                let value = super::descriptor(emitter.jvm_top(ty), false, false)?;
                let name = symbol.name();
                let name = name.as_str();
                let is_boolean = name.starts_with("is") && name.as_bytes().get(2).is_some_and(|c| c.is_ascii_uppercase());
                let renamed = |accessor: CallableSymbol| {
                    accessor.data().annotations.get().and_then(|a| super::annotation_string(a, "kotlin/jvm/JvmName"))
                };
                if let Some(getter) = accessors.getter.filter(|&g| has_body(emitter, g)) {
                    let jvm = renamed(getter).unwrap_or_else(|| if is_boolean { name.to_string() } else { format!("get{}", super::capitalize(name)) });
                    let mut m = MethodWriter::new(jvm, format!("({prefix}){value}"), access::PUBLIC);
                    emitter.nullable_annotation(&mut m.annotations, ty);
                    out.push(m);
                }
                if let Some(setter) = accessors.setter.filter(|&s| has_body(emitter, s)) {
                    let jvm = renamed(setter).unwrap_or_else(|| format!("set{}", if is_boolean { name[2..].to_string() } else { super::capitalize(name) }));
                    let mut m = MethodWriter::new(jvm, format!("({prefix}{value})V"), access::PUBLIC);
                    let mut annotations = ktrs_jvm::classfile::Annotations::default();
                    emitter.nullable_annotation(&mut annotations, ty);
                    m.invisible_parameter_annotations.push(annotations.invisible);
                    out.push(m);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Whether a source function or accessor (in any file of the session) has a body.
fn has_body(emitter: &Emitter<'_>, symbol: CallableSymbol) -> bool {
    let Origin::Source { file, decl, .. } = symbol.data().origin else { return false };
    match &emitter.phase.r.hir_file(file).decl(decl).kind {
        DeclKind::Function(f) => f.body.is_some(),
        DeclKind::PropertyAccessor(a) => a.body.is_some(),
        _ => false,
    }
}

/// `computeMustUseReturnValue`: an override takes its first overridden member's
/// `ReturnValueStatus`; library members carry it in their metadata (`CallableExtras`), which
/// the STATUS phase does not read.
pub(super) fn inherited_return_value_status(emitter: &Emitter<'_>, symbol: CallableSymbol) -> Status {
    let mut status = *symbol.data().status.get().expect("status resolved before emission");
    let rv = status_flags::RETURN_VALUE_MUST_USE | status_flags::RETURN_VALUE_IGNORABLE;
    if status.flags & rv != 0 || !status.has(status_flags::OVERRIDE) {
        return status;
    }
    let Some(kind) = OverriddenKind::of(symbol) else { return status };
    let Some(class) = symbol.data().dispatch_class.and_then(|id| emitter.phase.r.class_like(emitter.session, id)) else {
        return status;
    };
    let scope = emitter.phase.scope_session(emitter.session).unsubstituted_scope(class);
    prewarm(scope, kind, symbol.name());
    let mut first = None;
    process_all_overridden(scope, kind, symbol, &mut |base| {
        first = Some(unwrap_fake_overrides(base));
        ProcessorAction::Stop
    });
    let Some(base) = first else { return status };
    let base_flags = base.data().status.get().map_or(0, |s| s.flags & rv);
    let library = crate::library::extras::callable_extras(base).map(|e| e.return_value_status);
    status.flags |= base_flags
        | match library {
            Some(ReturnValueStatus::MustUse) => status_flags::RETURN_VALUE_MUST_USE,
            Some(ReturnValueStatus::ExplicitlyIgnorable) => status_flags::RETURN_VALUE_IGNORABLE,
            _ => 0,
        };
    status
}

fn inherited_by_superclass(emitter: &Emitter<'_>, class: ClassSymbol, name: ktrs_sema::name::Name, original: CallableSymbol) -> bool {
    if class.data().like == ClassLikeKind::Class(ClassKind::Interface) {
        return false;
    }
    let supers = class.data().supertypes.get().map(|s| s.as_ref()).unwrap_or(&[]);
    let superclass = supers.iter().filter_map(|t| t.class_id()).filter_map(|id| emitter.phase.r.class_like(emitter.session, id)).find(|s| {
        matches!(s.data().like, ClassLikeKind::Class(k) if k != ClassKind::Interface && k != ClassKind::AnnotationClass)
            && s.class_id().as_string() != "kotlin/Any"
    });
    let Some(superclass) = superclass else { return false };
    let scope = emitter.phase.scope_session(emitter.session).unsubstituted_scope(superclass);
    let mut found = false;
    prewarm(scope, OverriddenKind::Function, name);
    scope.process_functions_by_name(name, &mut |s| found |= unwrap_fake_overrides(s) == original);
    prewarm(scope, OverriddenKind::Property, name);
    scope.process_properties_by_name(name, &mut |s| found |= unwrap_fake_overrides(s) == original);
    found
}

fn in_private_class(emitter: &Emitter<'_>, symbol: CallableSymbol) -> bool {
    symbol
        .data()
        .dispatch_class
        .and_then(|id| emitter.phase.r.class_like(emitter.session, id))
        .is_some_and(|c| emitter.effectively_private(c))
}

/// `forceBoxedReturnType`: an override whose primitive return type overrides a member
/// returning a reference type (e.g. a type parameter) returns the boxed type.
pub(super) fn boxed_return(emitter: &Emitter<'_>, symbol: CallableSymbol) -> bool {
    let Some(status) = symbol.data().status.get() else { return false };
    if !status.has(status_flags::OVERRIDE) {
        return false;
    }
    let own = super::descriptor(emitter.jvm_top(crate::body::implicit::return_type(emitter.phase, symbol)), false, true);
    if !own.is_ok_and(|d| d.len() == 1 && d != "V") {
        return false;
    }
    let Some(kind) = OverriddenKind::of(symbol) else { return false };
    let Some(class) = symbol.data().dispatch_class.and_then(|id| emitter.phase.r.class_like(emitter.session, id)) else {
        return false;
    };
    let scope = emitter.phase.scope_session(emitter.session).unsubstituted_scope(class);
    prewarm(scope, kind, symbol.name());
    let mut boxed = false;
    process_all_overridden(scope, kind, symbol, &mut |base| {
        let original = unwrap_fake_overrides(base);
        let d = super::descriptor(emitter.jvm_top(crate::body::implicit::return_type(emitter.phase, original)), false, true);
        boxed |= d.is_ok_and(|d| d.len() > 1);
        ProcessorAction::Next
    });
    boxed
}
