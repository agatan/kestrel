//! JVM generic `Signature` strings for header emission.
//!
//! Wildcards follow the Kotlin JVM type mapper: declaration-site variance becomes `? extends` /
//! `? super` depending on where the type occurs (TypeMappingMode.kt, typeMappingUtil.kt
//! `getOptimalModeForSignaturePart`, AbstractTypeMapper `getVarianceForWildcard`, and
//! TypeSystemCommonBackendContext.kt `isMostPrecise*Argument` from the Kotlin project, Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: the mode objects are a closed enum.

use ktrs_sema::hir::{ClassKind, Modality};
use ktrs_sema::symbols::ClassLikeKind;
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId, Variance};

use super::{descriptor, mapped, Emitter};

/// Where a type occurs, which decides the declaration-site wildcards written for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    /// `GENERIC_ARGUMENT`: type-parameter bounds; declaration-site variance always written.
    Generic,
    /// `SUPER_TYPE`: immediate arguments of supertypes carry no declaration-site wildcards.
    Super,
    /// Return types and `val` fields (`canBeUsedInSupertypePosition = false`).
    Return,
    /// The contravariant-argument mode of [`Mode::Return`].
    ReturnContravariant,
    /// Value parameters and `var` fields (`canBeUsedInSupertypePosition = true`).
    Parameter,
}

impl Mode {
    fn skip(self) -> bool {
        matches!(self, Mode::Super | Mode::Return)
    }
    fn skip_if_possible(self) -> bool {
        matches!(self, Mode::Return | Mode::ReturnContravariant | Mode::Parameter)
    }
    /// `toGenericArgumentMode(effectiveVariance)`.
    fn argument(self, effective: Variance) -> Mode {
        match (self, effective) {
            (Mode::Super, _) => Mode::Generic,
            (Mode::Return, Variance::In) => Mode::ReturnContravariant,
            (Mode::Parameter, Variance::Invariant) => Mode::Return,
            (mode, _) => mode,
        }
    }
}

fn effective_variance(parameter: Variance, projection: Variance) -> Variance {
    if parameter == Variance::Invariant {
        projection
    } else if projection == Variance::Invariant || parameter == projection {
        parameter
    } else {
        Variance::Out
    }
}

impl Emitter<'_> {
    /// Signature of a top-level type: primitives stay unboxed.
    pub(super) fn type_signature(&self, t: TypeId, mode: Mode) -> Result<String, String> {
        self.signature(t, mode, false)
    }

    /// Signature of a type argument or bound: primitives are boxed.
    pub(super) fn boxed_signature(&self, t: TypeId, mode: Mode) -> Result<String, String> {
        self.signature(t, mode, true)
    }

    fn signature(&self, t: TypeId, mode: Mode, boxed: bool) -> Result<String, String> {
        let t = super::expand_aliases(self.phase.r, self.session, t);
        // Declarations see inline classes unboxed; type arguments keep the boxed class.
        let t = if boxed { t } else { self.jvm_top(t) };
        let t = super::suspend_function_as_plain(t).unwrap_or(t);
        match t.kind() {
            TypeKind::TypeParameter { param, .. } => Ok(format!("T{};", param.name().as_str())),
            TypeKind::Class { class, args, .. } if class.as_string() == "kotlin/Array" => {
                // `toGenericArgumentMode(effectiveVariance, ofArray = true)`: `Array<out T>`
                // (varargs) keeps the covariant mode for its element.
                let variance = match args.first() {
                    Some(Projection::Out(_)) => Variance::Out,
                    Some(Projection::In(_)) => Variance::In,
                    _ => Variance::Invariant,
                };
                Ok(format!(
                    "[{}",
                    args.first()
                        .and_then(|a| a.type_or_none())
                        .map(|t| self.signature(t, mode.argument(variance), true))
                        .transpose()?
                        .unwrap_or("Ljava/lang/Object;".into())
                ))
            }
            TypeKind::Class { class, args, .. } if !args.is_empty() => {
                let parameters = self.class_parameters(*class);
                // `Outer<A>.Inner<B>`: an inner class's arguments are its own, then its outers'.
                let own = self.own_parameter_count(*class);
                if own < args.len() {
                    let outer = class.outer().ok_or("inner class without outer")?;
                    let outer_type = TypeId::class(outer, args[own..].to_vec(), false);
                    let outer_sig = self.signature(outer_type, mode, true)?;
                    let mut s = format!("{}.{}", outer_sig.trim_end_matches(';'), class.short_name().as_str());
                    if own > 0 {
                        s.push('<');
                        self.arguments(&mut s, &parameters, &args[..own], mode)?;
                        s.push('>');
                    }
                    s.push(';');
                    return Ok(s);
                }
                let mut s = format!("L{}<", mapped(*class));
                self.arguments(&mut s, &parameters, args, mode)?;
                s.push_str(">;");
                Ok(s)
            }
            TypeKind::Flexible { lower, .. } => self.signature(*lower, mode, boxed),
            TypeKind::DefinitelyNotNull { original } => self.signature(*original, mode, boxed),
            _ => descriptor(t, boxed, false),
        }
    }

    /// Signature of a return type (`V` for `Unit`).
    pub(super) fn return_signature(&self, t: TypeId) -> Result<String, String> {
        if descriptor(t, false, true)? == "V" {
            Ok("V".into())
        } else {
            self.type_signature(t, Mode::Return)
        }
    }

    /// `<T:bound;U::interface;>`; an interface (or no class) bound leaves the class slot empty.
    pub(super) fn type_parameters_signature(&self, ps: &[TypeParamId]) -> Result<String, String> {
        if ps.is_empty() {
            return Ok(String::new());
        }
        let mut out = String::from("<");
        for p in ps {
            out.push_str(p.name().as_str());
            let first_is_interface = p.bounds().first().is_some_and(|b| match b.lower_bound_if_flexible().kind() {
                TypeKind::Class { class, .. } => self.phase.r.class_like(self.session, class.clone()).is_some_and(|c| {
                    matches!(c.data().like, ClassLikeKind::Class(ClassKind::Interface | ClassKind::AnnotationClass))
                }),
                _ => false,
            });
            if first_is_interface {
                out.push(':');
            }
            for &bound in p.bounds() {
                out.push(':');
                out.push_str(&self.boxed_signature(bound, Mode::Generic)?);
            }
        }
        out.push('>');
        Ok(out)
    }

    fn arguments(&self, s: &mut String, parameters: &[TypeParamId], args: &[Projection], mode: Mode) -> Result<(), String> {
        for (i, arg) in args.iter().enumerate() {
                    let declared = parameters.get(i).map_or(Variance::Invariant, |p| p.data().variance);
                    let (projection, ty) = match *arg {
                        Projection::Star => {
                            s.push('*');
                            continue;
                        }
                        Projection::In(t) => (Variance::In, t),
                        Projection::Out(t) => (Variance::Out, t),
                        Projection::Invariant(t) | Projection::Conflicting(t) => (Variance::Invariant, t),
                    };
                    match self.wildcard(declared, projection, ty, mode) {
                        Variance::In => s.push('-'),
                        Variance::Out => s.push('+'),
                        Variance::Invariant => {}
                    }
                    s.push_str(&self.signature(ty, mode.argument(effective_variance(declared, projection)), true)?);
                }
        Ok(())
    }

    fn own_parameter_count(&self, class: ktrs_sema::name::ClassId) -> usize {
        self.phase.r.class_like(self.session, class).map_or(0, |c| {
            c.data()
                .type_parameters
                .iter()
                .filter(|t| t.data().owner.get() == Some(&ktrs_sema::symbols::TypeParamOwner::Class(c)))
                .count()
        })
    }

    fn class_parameters(&self, class: ktrs_sema::name::ClassId) -> Vec<TypeParamId> {
        self.phase
            .r
            .class_like(self.session, class)
            .map(|c| c.data().type_parameters.to_vec())
            .unwrap_or_default()
    }

    /// `getVarianceForWildcard`.
    fn wildcard(&self, declared: Variance, projection: Variance, ty: TypeId, mode: Mode) -> Variance {
        if declared == Variance::Invariant {
            return projection;
        }
        if mode.skip() {
            return Variance::Invariant;
        }
        if projection == Variance::Invariant || projection == declared {
            if mode.skip_if_possible() {
                if declared == Variance::Out && !self.can_have_subtypes(ty) {
                    return Variance::Invariant;
                }
                if declared == Variance::In && is_any(ty) {
                    return Variance::Invariant;
                }
            }
            return declared;
        }
        Variance::Out
    }

    /// `canHaveSubtypesIgnoringNullability`.
    fn can_have_subtypes(&self, ty: TypeId) -> bool {
        let TypeKind::Class { class, args, .. } = ty.lower_bound_if_flexible().kind() else { return true };
        let Some(symbol) = self.phase.r.class_like(self.session, *class) else { return true };
        let data = symbol.data();
        let final_ = match data.like {
            ClassLikeKind::Class(ClassKind::EnumEntry | ClassKind::AnnotationClass | ClassKind::Object) => true,
            ClassLikeKind::Class(ClassKind::Class) => {
                data.status.get().is_some_and(|s| s.modality == Modality::Final)
            }
            _ => false,
        };
        if !final_ {
            return true;
        }
        for (i, arg) in args.iter().enumerate() {
            let Some(t) = arg.type_or_none() else { return true };
            let projection = match arg {
                Projection::In(_) => Variance::In,
                Projection::Out(_) => Variance::Out,
                _ => Variance::Invariant,
            };
            let declared = data.type_parameters.get(i).map_or(Variance::Invariant, |p| p.data().variance);
            match effective_variance(declared, projection) {
                Variance::Out if self.can_have_subtypes(t) => return true,
                Variance::In if !is_any(t) => return true,
                _ => {}
            }
        }
        false
    }
}

fn is_any(t: TypeId) -> bool {
    matches!(t.lower_bound_if_flexible().kind(), TypeKind::Class { class, .. } if class.as_string() == "kotlin/Any")
}
