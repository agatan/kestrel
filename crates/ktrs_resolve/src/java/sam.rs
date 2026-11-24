//! Port of the SAM interface detection of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/
//! resolve/FirSamResolver.kt (`resolveFunctionTypeIfSamInterface`,
//! `getSamInfoForPossibleSamType`, `getSingleAbstractMethodOrNull`) from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! Which interfaces (Java or Kotlin `fun interface`s) are SAM types, their single abstract
//! method and the function type a lambda converts to. SAM constructors and compiler-plugin SAM
//! conversion transformers are not ported.

use std::sync::LazyLock;

use parking_lot::RwLock;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, Modality};
use ktrs_sema::standard::{standard_class_ids, FunctionTypeKind};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{attr_flags, Args, Attrs, Projection, TypeId, TypeKind, TypeParamId};
use ktrs_sema::typesystem::substitution::substitutor_by_map;
use ktrs_sema::typesystem::type_utils::{is_trivial_flexible, new_flexible, standard_types};
use ktrs_sema::typesystem::TypeContext;

use super::enhancement::signature::enhanced_member_info;
use super::scopes::java_use_site_member_scope;
use crate::member_scopes::session::ScopeSession;
use crate::member_scopes::ScopeRef;

/// `SAMInfo`: the abstract method and its (unsubstituted) function type.
#[derive(Clone, Copy, Debug)]
pub struct SamInfo {
    pub symbol: CallableSymbol,
    pub function_type: TypeId,
}

/// `SamConversionInfo`.
#[derive(Clone, Copy, Debug)]
pub struct SamConversionInfo {
    pub functional_type: TypeId,
    pub sam_type: TypeId,
}

static RESOLVED: LazyLock<RwLock<FxHashMap<(usize, ClassSymbol), Option<SamInfo>>>> = LazyLock::new(Default::default);

/// `FirSamResolver` of a scope session.
pub struct SamResolver {
    pub ss: &'static ScopeSession,
}

const PUBLIC_METHOD_NAMES_IN_OBJECT: &[&str] = &["equals", "hashCode", "getClass", "wait", "notify", "notifyAll", "toString"];

fn is_java_or_enhancement(f: CallableSymbol) -> bool {
    f.data().origin.is_java() || enhanced_member_info(f).is_some()
}

fn is_abstract(f: CallableSymbol) -> bool {
    f.data().status.get().is_some_and(|s| s.modality == Modality::Abstract)
}

fn has_type_of(t: TypeId, class: ktrs_sema::name::ClassId, allow_nullable: bool) -> bool {
    let lower = t.lower_bound_if_flexible();
    let upper = t.upper_bound_if_flexible();
    lower.class_id() == Some(class) && (allow_nullable || !upper.is_marked_nullable() || t.is_flexible())
}

/// `isPublicInObject`.
fn is_public_in_object(f: CallableSymbol, check_only_name: bool) -> bool {
    if !is_java_or_enhancement(f) {
        return false;
    }
    let name = f.name().as_str();
    if !PUBLIC_METHOD_NAMES_IN_OBJECT.contains(&name) {
        return false;
    }
    if check_only_name {
        return true;
    }
    let Some(sig) = f.data().signature.get() else { return false };
    if sig.receiver.is_some() || !sig.context_parameters.is_empty() {
        return false;
    }
    let p = &sig.value_parameters;
    let ids = standard_class_ids();
    match name {
        "hashCode" | "getClass" | "notify" | "notifyAll" | "toString" => p.is_empty(),
        "equals" => p.len() == 1 && has_type_of(p[0].ty, ids.any, true),
        "wait" => match p.len() {
            0 => true,
            1 => has_type_of(p[0].ty, ids.long, false),
            2 => has_type_of(p[0].ty, ids.long, false) && has_type_of(p[1].ty, ids.int, false),
            _ => false,
        },
        _ => unreachable!(),
    }
}

/// `createFunctionType` for a SAM method.
fn function_type_for_abstract_method(f: CallableSymbol) -> TypeId {
    let d = f.data();
    let sig = d.signature.get().expect("SAM method signature");
    let kind = if d.status.get().is_some_and(|s| s.has(sf::SUSPEND)) {
        FunctionTypeKind::SuspendFunction
    } else {
        FunctionTypeKind::Function
    };
    let mut args: Args = Args::new();
    args.extend(sig.context_parameters.iter().map(|p| Projection::Invariant(p.ty)));
    args.extend(sig.receiver.map(Projection::Invariant));
    args.extend(sig.value_parameters.iter().map(|p| Projection::Invariant(p.ty)));
    let arity = args.len();
    args.push(Projection::Invariant(*d.return_type.get().expect("SAM method return type")));
    let mut attrs = Attrs::default();
    if sig.receiver.is_some() {
        attrs.flags |= attr_flags::EXTENSION_FUNCTION_TYPE;
    }
    attrs.context_function_type_params = sig.context_parameters.len() as u8;
    TypeId::class_with_attrs(kind.numbered_class_id(arity), args, false, attrs)
}

impl SamResolver {
    pub fn new(ss: &'static ScopeSession) -> SamResolver {
        SamResolver { ss }
    }

    fn use_site_scope(&self, class: ClassSymbol) -> ScopeRef {
        if class.data().origin.is_java() {
            java_use_site_member_scope(self.ss, class)
        } else {
            self.ss.unsubstituted_scope(class)
        }
    }

    /// `hasMoreThenOneAbstractFunctionOrHasAbstractProperty` over the declared members.
    fn has_more_than_one_abstract_function_or_abstract_property(&self, class: ClassSymbol) -> bool {
        super::facade::ensure_members(class);
        let Some(members) = class.data().members.get() else { return false };
        let mut was_abstract_function = false;
        for s in members.callables.values().flatten() {
            if s.kind() == CallableKind::Property && is_abstract(*s) {
                return true;
            }
            if s.kind() == CallableKind::Function && is_abstract(*s) && !is_public_in_object(*s, true) {
                if was_abstract_function {
                    return true;
                }
                was_abstract_function = true;
            }
        }
        false
    }

    /// `getSingleAbstractMethodOrNull`.
    fn single_abstract_method(&self, class: ClassSymbol) -> Option<CallableSymbol> {
        if class.data().like != ClassLikeKind::Class(ClassKind::Interface) || self.has_more_than_one_abstract_function_or_abstract_property(class) {
            return None;
        }
        let scope = self.use_site_scope(class);
        let mut result: Option<CallableSymbol> = None;
        let mut incorrect = false;
        let mut names: Vec<_> = scope.callable_names().iter().copied().collect();
        names.sort_by_key(|n| n.as_str());
        for name in names {
            if incorrect {
                break;
            }
            scope.process_properties_by_name(name, &mut |p| {
                if p.kind() == CallableKind::Property && is_abstract(p) {
                    incorrect = true;
                }
            });
            if incorrect {
                break;
            }
            scope.process_functions_by_name(name, &mut |f| {
                if !is_abstract(f) || is_public_in_object(f, false) {
                    return;
                }
                if result.is_some() {
                    incorrect = true;
                } else {
                    result = Some(f);
                }
            });
        }
        let r = result?;
        (!incorrect && r.data().type_parameters.is_empty()).then_some(r)
    }

    /// `resolveFunctionTypeIfSamInterface` (cached per scope session).
    pub fn resolve_function_type_if_sam_interface(&self, class: ClassSymbol) -> Option<SamInfo> {
        let key = (self.ss as *const ScopeSession as usize, class);
        if let Some(r) = RESOLVED.read().get(&key) {
            return *r;
        }
        let is_fun = class.data().status.get().is_some_and(|s| s.has(sf::FUN_INTERFACE));
        let info = if is_fun {
            self.single_abstract_method(class).map(|m| SamInfo {
                symbol: m,
                function_type: function_type_for_abstract_method(m),
            })
        } else {
            None
        };
        *RESOLVED.write().entry(key).or_insert(info)
    }

    /// `getSamInfoForPossibleSamType`.
    pub fn sam_info_for_possible_sam_type(&self, t: TypeId) -> Option<SamConversionInfo> {
        let ctx = TypeContext::new(self.ss.env);
        match t.kind() {
            TypeKind::Class { .. } => Some(SamConversionInfo {
                functional_type: self.function_type_for_possible_sam_type(ctx.fully_expanded_type(t))?,
                sam_type: t,
            }),
            TypeKind::Flexible { lower, upper } => {
                let lower_type = self.sam_info_for_possible_sam_type(*lower)?.functional_type;
                if is_trivial_flexible(t) {
                    Some(SamConversionInfo {
                        functional_type: ctx.to_trivial_flexible_type(lower_type.lower_bound_if_flexible()),
                        sam_type: t,
                    })
                } else {
                    let upper_type = self.sam_info_for_possible_sam_type(*upper)?.functional_type;
                    Some(SamConversionInfo {
                        functional_type: new_flexible(lower_type.lower_bound_if_flexible(), upper_type.upper_bound_if_flexible()),
                        sam_type: t,
                    })
                }
            }
            TypeKind::Captured { constructor, .. } => constructor.data().lower_type.and_then(|l| self.sam_info_for_possible_sam_type(l)),
            _ => None,
        }
    }

    /// `getFunctionTypeForPossibleSamType`.
    fn function_type_for_possible_sam_type(&self, t: TypeId) -> Option<TypeId> {
        let class = t
            .class_id()
            .and_then(|c| self.ss.env.class_symbol(c))
            .filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)))?;
        let info = self.resolve_function_type_if_sam_interface(class)?;
        let ctx = TypeContext::new(self.ss.env);
        let substitutor = substitutor_with_upper_bounds(self.ss, &class.data().type_parameters, t);
        let function_type = substitutor.substitute_or_self(ctx, info.function_type);
        Some(ctx.with_nullability_of(function_type, t))
    }
}

/// `buildSubstitutorWithUpperBounds`: star projections become the first bound (unless it refers
/// to the class's type parameters).
fn substitutor_with_upper_bounds(
    ss: &ScopeSession,
    params: &[TypeParamId],
    t: TypeId,
) -> Box<dyn ktrs_sema::typesystem::substitution::ConeSubstitutor> {
    let args = t.type_arguments();
    let map: SmallVec<[(TypeParamId, TypeId); 4]> = params
        .iter()
        .zip(args.iter())
        .map(|(p, a)| {
            let ty = a.type_or_none().unwrap_or_else(|| match ss.env.type_parameter_bounds(*p).first() {
                Some(b) => {
                    let refers = ktrs_sema::typesystem::type_utils::contains(
                        *b,
                        &mut |x| matches!(x.kind(), TypeKind::TypeParameter { param, .. } if params.contains(param)),
                    );
                    if refers {
                        TypeId::error(ktrs_sema::types::ErrorKind::CannotInferTypeParameterType {
                            parameter: *p,
                            reason: format!("Parameter {} has a cycle in its upper bounds", p.name().as_str()).into(),
                        })
                    } else {
                        *b
                    }
                }
                None => standard_types().nullable_any,
            });
            (*p, ty)
        })
        .collect();
    substitutor_by_map(map, false)
}
