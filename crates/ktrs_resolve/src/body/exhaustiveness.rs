//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/
//! FirWhenExhaustivenessComputer.kt and `collectAllSubclassesOfSealed` of compiler/fir/
//! semantics.api/src/org/jetbrains/kotlin/fir/declarations/FirSealedSiblingsCalculator.kt from
//! the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust. Union (rich error) types and
//! `expect` classes are not modeled; `ImprovedExhaustivenessChecksIn23` (subtyping-based sealed
//! checks) is the only sealed branch processing (its predecessor is pre-2.3 behavior).

use rustc_hash::FxHashSet;

use ktrs_sema::hir::{ClassKind, EqualityOperator, ExhaustivenessStatus, ExprId, ExprKind, LiteralValue, Modality, Reference, ResolvedSymbol, TypeOperator, WhenMissingCase};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableKind, ClassLikeKind, ClassSymbol};
use ktrs_sema::types::{TypeId, TypeKind};
use ktrs_sema::typesystem::type_utils as tu;
use ktrs_sema::typesystem::LanguageFeature;

use super::transformer::BodyResolver;
use super::LocalSymbol;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Checker {
    Boolean,
    Enum,
    Sealed,
    Nothing,
    Nullable,
    SelfType,
}

impl BodyResolver {
    /// `FirWhenExhaustivenessComputer.computeExhaustivenessStatus`.
    pub fn compute_exhaustiveness_status(&mut self, id: ExprId) -> ExhaustivenessStatus {
        let has_else = self.when_has_else_branch(id);
        let Some(subject_type) = self.when_subject_type(id) else {
            return if has_else {
                ExhaustivenessStatus::ProperlyExhaustive
            } else {
                ExhaustivenessStatus::NotExhaustive { reasons: vec![WhenMissingCase::Unknown], subject_type: None }
            };
        };
        let minimum = self.minimum_bound_if_flexible(subject_type);
        if has_else {
            let upper = subject_type.upper_bound_if_flexible();
            let upper_status = self.exhaustiveness_for_type(id, upper);
            return if upper_status == ExhaustivenessStatus::ProperlyExhaustive {
                ExhaustivenessStatus::RedundantlyExhaustive
            } else {
                ExhaustivenessStatus::ProperlyExhaustive
            };
        }
        self.exhaustiveness_for_type(id, minimum)
    }

    fn when_has_else_branch(&self, id: ExprId) -> bool {
        let ExprKind::When { branches, .. } = self.kind(id) else { return false };
        branches.iter().any(|b| matches!(self.kind(b.condition), ExprKind::ElseIfTrue))
    }

    /// `getSubjectType`.
    fn when_subject_type(&mut self, id: ExprId) -> Option<TypeId> {
        let ExprKind::When { subject_variable: Some(v), .. } = self.kind(id).clone() else { return None };
        let decl = self.arena.decls[v.idx()].clone();
        let ktrs_sema::hir::DeclKind::Property(p) = &decl.kind else { return None };
        let is_implicit_subject = decl.origin == ktrs_sema::hir::DeclOrigin::ImplicitWhenSubject;
        let has_explicit_type = !matches!(self.arena.type_ref(p.return_type).kind, ktrs_sema::hir::TypeRefKind::Implicit);
        let use_variable_type = !is_implicit_subject && (!self.supports(LanguageFeature::ImprovedExhaustivenessCheckForSubjectVariable24) || has_explicit_type);
        let t = if use_variable_type {
            match self.local_symbol(v) {
                Some(LocalSymbol::Callable(c)) => Some(self.return_type_of(c)),
                _ => None,
            }
        } else {
            None
        };
        let t = t.or_else(|| p.initializer.and_then(|i| self.ty(i.root)))?;
        Some(self.fully_expanded_type(t))
    }

    /// `minimumBoundIfFlexible`.
    fn minimum_bound_if_flexible(&self, t: TypeId) -> TypeId {
        match t.kind() {
            TypeKind::Dynamic { upper, lower } => {
                if self.supports(LanguageFeature::ImprovedExhaustivenessChecksIn21) {
                    *upper
                } else {
                    *lower
                }
            }
            TypeKind::Flexible { lower, .. } => *lower,
            _ => t,
        }
    }

    /// `computeExhaustivenessStatus(whenExpression, subjectType)`.
    fn exhaustiveness_for_type(&mut self, id: ExprId, subject_type: TypeId) -> ExhaustivenessStatus {
        let approximated = super::implicit::approximate_to_super_type_final_for_exhaustiveness(self, subject_type);
        let empty = matches!(self.kind(id), ExprKind::When { branches, .. } if branches.is_empty());
        if empty && tu::is_nothing(approximated) {
            return ExhaustivenessStatus::ExhaustiveAsNothing;
        }
        let mut status: Option<ExhaustivenessStatus> = None;
        for component in self.unwrap_type_parameter_and_intersection_types(approximated) {
            let local = self.status_for_non_intersection_type(id, component);
            if local == Some(ExhaustivenessStatus::ProperlyExhaustive) {
                return ExhaustivenessStatus::ProperlyExhaustive;
            }
            if local.is_some() && status.is_none() {
                status = local;
            }
        }
        status.unwrap_or(ExhaustivenessStatus::NotExhaustive { reasons: vec![WhenMissingCase::Unknown], subject_type: Some(approximated) })
    }

    /// `unwrapTypeParameterAndIntersectionTypes`.
    fn unwrap_type_parameter_and_intersection_types(&self, t: TypeId) -> Vec<TypeId> {
        let improved = self.supports(LanguageFeature::ImprovedExhaustivenessChecksIn21);
        match t.kind() {
            TypeKind::Intersection { types, .. } => types.to_vec(),
            TypeKind::TypeParameter { param, .. } if improved => {
                let mut out = Vec::new();
                for b in param.data().bounds.get().map(|b| b.to_vec()).unwrap_or_default() {
                    out.extend(self.unwrap_type_parameter_and_intersection_types(b));
                }
                out.push(t);
                out
            }
            TypeKind::DefinitelyNotNull { original } if improved => self
                .unwrap_type_parameter_and_intersection_types(*original)
                .into_iter()
                .map(|x| self.ctx.make_definitely_not_null_or_not_null(x, false))
                .collect(),
            _ => vec![t],
        }
    }

    fn regular_class_of(&self, t: TypeId) -> Option<ClassSymbol> {
        let c = t.lower_bound_if_flexible();
        let c = match c.kind() {
            TypeKind::DefinitelyNotNull { original } => *original,
            _ => c,
        };
        let sym = self.r.class_like(self.session, c.class_id()?)?;
        matches!(sym.data().like, ClassLikeKind::Class(_)).then_some(sym)
    }

    /// `getCheckers`.
    fn checkers_for(&self, t: TypeId) -> Vec<Checker> {
        let mut out = Vec::new();
        if t.class_id() == Some(standard_class_ids().boolean) {
            out.push(Checker::Boolean);
        }
        if let Some(c) = self.regular_class_of(t) {
            if c.data().like == ClassLikeKind::Class(ClassKind::EnumClass) {
                out.push(Checker::Enum);
            }
            if self.r.modality(c) == Modality::Sealed {
                out.push(Checker::Sealed);
            }
        }
        if tu::is_nothing(t) || tu::is_nullable_nothing(t) {
            out.push(Checker::Nothing);
        }
        if !out.is_empty() && t.is_marked_nullable() {
            out.push(Checker::Nullable);
        }
        if out.is_empty() {
            out.push(Checker::SelfType);
        }
        out
    }

    /// `computeStatusForNonIntersectionType`.
    fn status_for_non_intersection_type(&mut self, id: ExprId, t: TypeId) -> Option<ExhaustivenessStatus> {
        let checkers = self.checkers_for(t);
        let mut missing = Vec::new();
        for c in &checkers {
            self.compute_missing_cases(*c, id, t, &mut missing);
        }
        let empty = matches!(self.kind(id), ExprKind::When { branches, .. } if branches.is_empty());
        if missing.is_empty() && empty {
            missing.push(WhenMissingCase::Unknown);
        }
        Some(if missing.is_empty() { ExhaustivenessStatus::ProperlyExhaustive } else { ExhaustivenessStatus::NotExhaustive { reasons: missing, subject_type: Some(t) } })
    }

    /// The conditions that participate in exhaustiveness (`AbstractConditionChecker`): branch
    /// conditions without guards, through `||`.
    fn exhaustiveness_conditions(&self, id: ExprId) -> Vec<ExprId> {
        let ExprKind::When { branches, .. } = self.kind(id) else { return Vec::new() };
        let mut out = Vec::new();
        let mut stack: Vec<ExprId> = branches.iter().filter(|b| !b.has_guard).map(|b| b.condition).collect();
        stack.reverse();
        while let Some(c) = stack.pop() {
            match self.kind(c) {
                ExprKind::BooleanOperator { is_and: false, left, right } => {
                    stack.push(*right);
                    stack.push(*left);
                }
                _ => out.push(c),
            }
        }
        out
    }

    /// `(whenExpression.subjectVariable?.initializer as? FirSmartCastExpression)?.lowerTypesFromSmartCast`
    /// with `DataFlowBasedExhaustiveness`: values the subject is known not to be.
    fn subject_lower_types(&self, id: ExprId) -> Vec<ktrs_sema::hir::SmartcastLowerType> {
        if !self.supports(LanguageFeature::DataFlowBasedExhaustiveness) {
            return Vec::new();
        }
        let ExprKind::When { subject_variable: Some(v), .. } = self.kind(id) else { return Vec::new() };
        let ktrs_sema::hir::DeclKind::Property(p) = &self.arena.decls[v.idx()].kind else { return Vec::new() };
        match p.initializer.map(|i| self.kind(i.root)) {
            Some(ExprKind::SmartCast { lower_types, .. }) => lower_types.clone(),
            _ => Vec::new(),
        }
    }

    fn compute_missing_cases(&mut self, checker: Checker, id: ExprId, t: TypeId, out: &mut Vec<WhenMissingCase>) {
        let conditions = self.exhaustiveness_conditions(id);
        let known_non_values = self.subject_lower_types(id);
        match checker {
            Checker::Nothing => {}
            Checker::Nullable => {
                if self.is_null_branch_missing(&conditions) {
                    out.push(WhenMissingCase::NullIsMissing);
                }
            }
            Checker::Boolean => {
                if self.supports(LanguageFeature::ImprovedExhaustivenessChecksIn21) && self.is_exhaustive_through_self_type_check(&conditions, t) {
                    return;
                }
                let (mut has_true, mut has_false) = (false, false);
                for l in &known_non_values {
                    match l {
                        ktrs_sema::hir::SmartcastLowerType::BooleanLiteral(true) => has_true = true,
                        ktrs_sema::hir::SmartcastLowerType::BooleanLiteral(false) => has_false = true,
                        _ => {}
                    }
                }
                for c in &conditions {
                    if let ExprKind::Equality { op: EqualityOperator::Eq | EqualityOperator::Identity, right, .. } = self.kind(*c) {
                        if let ExprKind::Literal { value: LiteralValue::Bool(b), .. } = self.kind(*right) {
                            if *b {
                                has_true = true;
                            } else {
                                has_false = true;
                            }
                        }
                    }
                }
                if !has_true {
                    out.push(WhenMissingCase::BooleanIsMissing(true));
                }
                if !has_false {
                    out.push(WhenMissingCase::BooleanIsMissing(false));
                }
            }
            Checker::Enum => {
                if self.is_exhaustive_through_self_type_check(&conditions, t) {
                    return;
                }
                let Some(class) = self.regular_class_of(t) else { return };
                let entries: Vec<_> = crate::java::facade::class_members(class).map(|m| m.enum_entries.clone()).unwrap_or_default();
                let mut not_checked: Vec<_> = entries;
                not_checked.retain(|e| !known_non_values.contains(&ktrs_sema::hir::SmartcastLowerType::Symbol(ResolvedSymbol::Callable(*e))));
                for c in &conditions {
                    if let ExprKind::Equality { op: EqualityOperator::Eq | EqualityOperator::Identity, right, .. } = self.kind(*c) {
                        let right = self.unwrap_smartcast_expression(*right);
                        if let Some(Reference::ResolvedNamed { symbol: ResolvedSymbol::Callable(s), .. }) = self.callee_of(right) {
                            if s.kind() == CallableKind::EnumEntry {
                                not_checked.retain(|e| e != s);
                            }
                        }
                    }
                }
                for e in not_checked {
                    out.push(WhenMissingCase::EnumCheckIsMissing(e.data().id));
                }
            }
            Checker::Sealed => {
                let Some(class) = self.regular_class_of(t) else { return };
                let all = self.collect_all_subclasses_if_sealed(class);
                let mut checked: FxHashSet<ClassSymbol> = FxHashSet::default();
                // `inferVariantsFromSubjectSmartCast`: known non-types of the subject count as
                // checked branches.
                let inferred = known_non_values.iter().filter_map(|l| match l {
                    ktrs_sema::hir::SmartcastLowerType::Cone(ty) => self.fully_expanded_type(*ty).class_id().and_then(|c| self.r.class_like(self.session, c)),
                    ktrs_sema::hir::SmartcastLowerType::Symbol(ResolvedSymbol::Class(c)) => Some(*c),
                    _ => None,
                });
                let mut branches: Vec<(ClassSymbol, bool)> = inferred.map(|s| (s, false)).collect();
                for c in &conditions {
                    let (symbol, negated) = match self.kind(*c) {
                        ExprKind::Equality { op, right, .. } => {
                            let negated = matches!(op, EqualityOperator::NotEq | EqualityOperator::NotIdentity);
                            let right = self.unwrap_smartcast_expression(*right);
                            match self.kind(right) {
                                ExprKind::ResolvedQualifier(q) => match q.accessed_object {
                                    Some(s) => (s, negated),
                                    None => continue,
                                },
                                _ => continue,
                            }
                        }
                        ExprKind::TypeOperator { op: op @ (TypeOperator::Is | TypeOperator::NotIs), type_ref, .. } => {
                            let Some(ct) = self.arena.type_ref(*type_ref).ty else { continue };
                            let ct = self.fully_expanded_type(ct);
                            let Some(s) = ct.class_id().and_then(|c| self.r.class_like(self.session, c)) else { continue };
                            (s, *op == TypeOperator::NotIs)
                        }
                        _ => continue,
                    };
                    branches.push((symbol, negated));
                }
                for (symbol, negated) in branches {
                    for sub in &all {
                        let is_sub = self.is_subclass_of(*sub, symbol);
                        let hit = if negated { !is_sub && !self.is_subclass_of(symbol, *sub) } else { is_sub };
                        if hit {
                            checked.insert(*sub);
                        }
                    }
                }
                for sub in all {
                    if checked.contains(&sub) {
                        continue;
                    }
                    if sub.data().like == ClassLikeKind::Class(ClassKind::EnumClass) {
                        self.compute_missing_cases(Checker::Enum, id, crate::member_scopes::default_type(sub), out);
                    } else {
                        let is_singleton = matches!(sub.data().like, ClassLikeKind::Class(ClassKind::Object | ClassKind::EnumEntry));
                        let n = self.r.own_type_parameter_count(sub) as u32;
                        out.push(WhenMissingCase::IsTypeCheckIsMissing { class_id: sub.class_id(), is_singleton, num_type_args: n });
                    }
                }
            }
            Checker::SelfType => {
                if !self.is_exhaustive_through_self_type_check(&conditions, t) {
                    out.push(WhenMissingCase::Unknown);
                }
            }
        }
    }

    fn is_null_branch_missing(&self, conditions: &[ExprId]) -> bool {
        for c in conditions {
            match self.kind(*c) {
                ExprKind::Equality { right, .. } => {
                    if self.ty(*right).is_some_and(tu::is_nullable_nothing) {
                        return false;
                    }
                }
                ExprKind::TypeOperator { op: TypeOperator::Is, type_ref, .. } => {
                    if self.arena.type_ref(*type_ref).ty.is_some_and(tu::is_marked_or_flexibly_nullable) {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    }

    /// `WhenSelfTypeExhaustivenessChecker.isExhaustiveThroughSelfTypeCheck`.
    fn is_exhaustive_through_self_type_check(&self, conditions: &[ExprId], t: TypeId) -> bool {
        if tu::is_marked_or_flexibly_nullable(t) && self.is_null_branch_missing(conditions) {
            return false;
        }
        let converted = self.ctx.with_nullability(t, false);
        let data_flow = self.supports(LanguageFeature::DataFlowBasedExhaustiveness);
        let mut checked = Vec::new();
        for c in conditions {
            match self.kind(*c) {
                ExprKind::TypeOperator { op: TypeOperator::Is, type_ref, .. } => {
                    if let Some(ct) = self.arena.type_ref(*type_ref).ty {
                        checked.push(ct);
                    }
                }
                ExprKind::Equality { op: EqualityOperator::Eq | EqualityOperator::Identity, right, .. } if data_flow => {
                    if let ExprKind::ResolvedQualifier(q) = self.kind(*right) {
                        if let Some(s) = q.symbol {
                            if s.data().like == ClassLikeKind::Class(ClassKind::Object) {
                                if let Some(rt) = self.ty(*right) {
                                    checked.push(rt);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        // `isSubtypeOf(it, session)`: error types are not equal to anything.
        checked.into_iter().any(|ct| self.ctx.is_subtype_of_types(converted, ct, false))
    }

    /// `collectAllSubclassesIfSealed`: the non-sealed leaves of a sealed hierarchy.
    pub(super) fn collect_all_subclasses_if_sealed(&self, class: ClassSymbol) -> Vec<ClassSymbol> {
        let mut out = Vec::new();
        let mut visited = FxHashSet::default();
        visited.insert(class);
        self.collect_subclasses(class, &mut visited, &mut out);
        out
    }

    fn collect_subclasses(&self, class: ClassSymbol, visited: &mut FxHashSet<ClassSymbol>, out: &mut Vec<ClassSymbol>) {
        if !matches!(class.data().like, ClassLikeKind::Class(_)) || self.r.modality(class) != Modality::Sealed {
            if !out.contains(&class) {
                out.push(class);
            }
            return;
        }
        let inheritors: Vec<ClassId> = class.data().sealed_inheritors.get().map(|i| i.to_vec()).unwrap_or_default();
        for id in inheritors {
            let Some(inheritor) = self.r.class_like(self.session, id) else { continue };
            if !visited.insert(inheritor) {
                continue;
            }
            self.collect_subclasses(inheritor, visited, out);
        }
    }

    /// `isSubclassOf(other, isStrict = false, lookupInterfaces = true)`.
    pub(super) fn is_subclass_of(&self, sub: ClassSymbol, sup: ClassSymbol) -> bool {
        if sub == sup {
            return true;
        }
        let mut stack = vec![sub];
        let mut visited = FxHashSet::default();
        while let Some(c) = stack.pop() {
            if !visited.insert(c) {
                continue;
            }
            for st in self.r.supertypes(c) {
                let Some(s) = self.fully_expanded_type(*st).class_id().and_then(|id| self.r.class_like(self.session, id)) else { continue };
                if s == sup {
                    return true;
                }
                stack.push(s);
            }
        }
        false
    }
}
