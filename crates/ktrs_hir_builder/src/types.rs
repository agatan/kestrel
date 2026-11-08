//! Type references, type projections, type parameters and annotations.
//!
//! Port of `toFirType`, `convertKtTypeElement`, `visitTypeProjection`, `visitAnnotationEntry`,
//! `extractTypeParameter`, `convertDanglingTypeParameters` and `addTypeConstraints` of
//! compiler/fir/raw-fir/psi2fir/src/org/jetbrains/kotlin/fir/builder/PsiRawFirBuilder.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::*;
use ktrs_sema::hir::AnnotationUseSiteTarget;
use ktrs_sema::name::Name;
use ktrs_sema::types::Variance as SemaVariance;
use ktrs_syntax::ast::*;
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::NodeId;
use smallvec::SmallVec;

use crate::{names, Builder};

impl Builder<'_> {
    pub(crate) fn to_fir_or_implicit_type(&mut self, r: Option<KtTypeReference>) -> TypeRefId {
        match r {
            Some(r) => self.to_fir_type(r),
            None => self.implicit_type(),
        }
    }

    pub(crate) fn to_fir_or_unit_type(&mut self, r: Option<KtTypeReference>) -> TypeRefId {
        match r {
            Some(r) => self.to_fir_type(r),
            None => self.implicit_unit_type(),
        }
    }

    /// `toFirOrErrorType`.
    pub(crate) fn to_fir_or_error_type(&mut self, r: Option<KtTypeReference>) -> TypeRefId {
        match r {
            Some(r) => self.to_fir_type(r),
            None => self.type_ref(
                Source::NONE,
                TypeRefKind::Error { diagnostic: Diagnostic::syntax("Incomplete code"), partially_resolved: None },
            ),
        }
    }

    /// `createNoTypeForParameterTypeRef`.
    pub(crate) fn create_no_type_for_parameter_type_ref(&mut self, parameter_source: Source) -> TypeRefId {
        self.type_ref(
            parameter_source,
            TypeRefKind::Error {
                diagnostic: Diagnostic::new(DiagnosticKind::ValueParameterWithNoTypeAnnotation, "No type for parameter"),
                partially_resolved: None,
            },
        )
    }

    /// `KtTypeReference.toFirType()`.
    pub(crate) fn to_fir_type(&mut self, type_reference: KtTypeReference) -> TypeRefId {
        let t = self.t;
        let source = self.src(type_reference.0);
        let type_element = type_reference.type_element(t);
        let is_nullable = matches!(type_element, Some(KtTypeElement::Nullable(_)));
        let mut all_modifier_lists: Vec<KtModifierList> = type_reference.all_modifier_lists(t).collect();
        let mut unwrapped = type_element;
        while let Some(KtTypeElement::Nullable(n)) = unwrapped {
            all_modifier_lists.extend(n.all_modifier_lists(t));
            unwrapped = n.inner_type(t);
        }
        let kind = match unwrapped {
            Some(KtTypeElement::Dynamic(_)) => TypeRefKind::Dynamic { nullable: is_nullable },
            Some(KtTypeElement::User(user)) => match user.reference_expression(t) {
                Some(reference) => self.convert_kt_type_element(source, is_nullable, user, reference),
                None => {
                    let partially_resolved = user.qualifier(t).and_then(|qualifier| {
                        let reference = qualifier.reference_expression(t)?;
                        let qs = self.src(qualifier.0);
                        let kind = self.convert_kt_type_element(qs, false, qualifier, reference);
                        Some(self.type_ref(qs, kind))
                    });
                    TypeRefKind::Error { diagnostic: Diagnostic::syntax("Incomplete user type"), partially_resolved }
                }
            },
            Some(KtTypeElement::Function(function_type)) => {
                let is_suspend = all_modifier_lists.iter().any(|m| m.has_modifier(t, SUSPEND_KEYWORD));
                let receiver = function_type.receiver_type_reference(t).map(|r| self.to_fir_type(r));
                let return_type = self.to_fir_or_error_type(function_type.return_type_reference(t));
                let mut parameters = Vec::new();
                for value_parameter in function_type.parameters(t).collect::<Vec<_>>() {
                    let parameter_source = self.src(value_parameter.0);
                    let type_ref = match value_parameter.type_reference(t) {
                        Some(r) => self.to_fir_type(r),
                        None => self.create_no_type_for_parameter_type_ref(parameter_source),
                    };
                    parameters.push(FunctionTypeParameter {
                        name: value_parameter.name(t).map(Name::new),
                        type_ref,
                        source: parameter_source,
                    });
                }
                let mut context_parameters = Vec::new();
                if let Some(list) = function_type.context_parameter_list(t) {
                    for receiver in list.context_receivers(t).collect::<Vec<_>>() {
                        if let Some(r) = receiver.type_reference(t) {
                            context_parameters.push(self.to_fir_type(r));
                        }
                    }
                    for parameter in list.context_parameters(t).collect::<Vec<_>>() {
                        if let Some(r) = parameter.type_reference(t) {
                            context_parameters.push(self.to_fir_type(r));
                        }
                    }
                }
                TypeRefKind::Function { receiver, context_parameters: context_parameters.into(), parameters: parameters.into(), return_type, is_suspend, nullable: is_nullable }
            }
            Some(KtTypeElement::Intersection(intersection)) => {
                let left = self.to_fir_or_error_type(intersection.left_type_ref(t));
                let right = self.to_fir_or_error_type(intersection.right_type_ref(t));
                TypeRefKind::Intersection { left, right, nullable: is_nullable }
            }
            Some(KtTypeElement::Union(union)) => {
                let types = union.types(t).collect::<Vec<_>>().into_iter().map(|r| self.to_fir_type(r)).collect();
                TypeRefKind::Union { types, nullable: is_nullable }
            }
            // `KtNullableType` without inner type, or no type element at all.
            Some(KtTypeElement::Nullable(_)) | None => {
                TypeRefKind::Error { diagnostic: Diagnostic::syntax("Incomplete code"), partially_resolved: None }
            }
        };
        let id = self.type_ref(source, kind);
        let mut annotations = Vec::new();
        for modifier_list in all_modifier_lists {
            for entry in modifier_list.annotation_entries(t) {
                annotations.push(self.visit_annotation_entry(entry));
            }
        }
        self.arena.type_refs[id.idx()].annotations = annotations.into();
        id
    }

    /// `convertKtTypeElement`.
    fn convert_kt_type_element(
        &mut self,
        source: Source,
        is_nullable: bool,
        user_type: KtUserType,
        reference: KtSimpleNameExpression,
    ) -> TypeRefKind {
        let t = self.t;
        let mut qualifier: SmallVec<[QualifierPart; 1]> = SmallVec::new();
        let mut kt_qualifier = Some(user_type);
        let mut reference_expression = Some(reference);
        while let (Some(q), Some(r)) = (kt_qualifier, reference_expression) {
            let type_arguments = self.append_type_arguments(&q.type_arguments(t));
            qualifier.push(QualifierPart {
                name: Name::identifier(r.referenced_name(t)),
                source: self.src(r.0),
                type_arguments: type_arguments.into_iter().collect(),
            });
            kt_qualifier = q.qualifier(t);
            reference_expression = kt_qualifier.and_then(|q| q.reference_expression(t));
        }
        qualifier.reverse();
        let _ = source;
        TypeRefKind::User { qualifier, nullable: is_nullable }
    }

    /// `appendTypeArguments`.
    pub(crate) fn append_type_arguments(&mut self, args: &[KtTypeProjection]) -> Vec<TypeProjectionRef> {
        args.iter().map(|a| self.visit_type_projection(*a)).collect()
    }

    /// `visitTypeProjection`.
    pub(crate) fn visit_type_projection(&mut self, type_projection: KtTypeProjection) -> TypeProjectionRef {
        let t = self.t;
        let projection_kind = type_projection.projection_kind(t);
        let projection_source = self.src(type_projection.0);
        if projection_kind == KtProjectionKind::Star {
            return TypeProjectionRef::Star(projection_source);
        }
        let type_reference = type_projection.type_reference(t);
        let in_call = t
            .parent(type_projection.0)
            .filter(|p| t.kind(*p) == TYPE_ARGUMENT_LIST)
            .and_then(|p| t.parent(p))
            .is_some_and(|g| t.kind(g) == CALL_EXPRESSION);
        if in_call && type_reference.is_some_and(|r| r.is_placeholder(t)) {
            return TypeProjectionRef::Placeholder(projection_source);
        }
        let fir_type = self.to_fir_or_error_type(type_reference);
        match projection_kind {
            KtProjectionKind::In => TypeProjectionRef::In(fir_type, projection_source),
            KtProjectionKind::Out => TypeProjectionRef::Out(fir_type, projection_source),
            _ => TypeProjectionRef::Invariant(fir_type, projection_source),
        }
    }

    // ----------------------------------------------------------------------- annotations

    /// `KtAnnotated.extractAnnotationsTo(container)`.
    pub(crate) fn convert_annotation_entries(&mut self, entries: &[KtAnnotationEntry]) -> Vec<ExprId> {
        entries.iter().map(|e| self.visit_annotation_entry(*e)).collect()
    }

    pub(crate) fn extract_annotations<N: KtModifierListOwner>(&mut self, owner: N) -> Vec<ExprId> {
        let entries = owner.annotation_entries(self.t);
        self.convert_annotation_entries(&entries)
    }

    /// `visitAnnotationEntry`.
    pub(crate) fn visit_annotation_entry(&mut self, annotation_entry: KtAnnotationEntry) -> ExprId {
        let t = self.t;
        self.with_forced_local_context(|b| {
            let use_site_target = annotation_entry
                .use_site_target(t)
                .and_then(|u| u.annotation_use_site_target(t))
                .map(convert_use_site_target);
            let is_error = use_site_target == Some(AnnotationUseSiteTarget::All)
                && t.parent(annotation_entry.0).is_some_and(|p| t.kind(p) == ANNOTATION);
            let type_ref = b.to_fir_or_error_type(annotation_entry.type_reference(t));
            let (arguments, arguments_body) = b.with_body_arena(|b| b.extract_arguments(&annotation_entry.value_arguments(t)));
            let callee = match &b.tr(type_ref).kind {
                TypeRefKind::User { qualifier, .. } => qualifier.last().map(|q| q.name),
                _ => None,
            }
            .unwrap_or(*names::NO_ANNOTATION_NAME);
            let callee_source = match annotation_entry.type_reference(t).and_then(|r| r.type_element(t)) {
                Some(KtTypeElement::User(u)) => u.reference_expression(t).map(|r| b.src(r.0)).unwrap_or(Source::NONE),
                _ => Source::NONE,
            };
            let type_arguments = b.append_type_arguments(&annotation_entry.type_arguments(t));
            let error = is_error.then(|| {
                Diagnostic::new(
                    DiagnosticKind::MultipleAnnotationWithAllTarget,
                    "Multiple annotation syntax with @all use-site target is forbidden",
                )
            });
            let source = b.src(annotation_entry.0);
            b.expr(
                source,
                ExprKind::AnnotationCall { use_site_target, type_ref, callee, callee_source, arguments: arguments.into(), arguments_body, type_arguments: type_arguments.into(), error: error.map(Box::new), resolved: None },
            )
        })
    }

    /// `useSiteTarget` of an annotation call.
    pub(crate) fn use_site_target_of(&self, annotation: ExprId) -> Option<AnnotationUseSiteTarget> {
        match &self.e(annotation).kind {
            ExprKind::AnnotationCall { use_site_target, .. } => *use_site_target,
            _ => None,
        }
    }

    /// `filterUseSiteTarget(target)`: copies of the annotations with the target, with a
    /// `FromUseSiteTarget` source.
    pub(crate) fn filter_use_site_target(&mut self, annotations: &[ExprId], target: AnnotationUseSiteTarget) -> Vec<ExprId> {
        let mut out = Vec::new();
        for &a in annotations {
            if self.use_site_target_of(a) == Some(target) {
                let mut copy = self.e(a).clone();
                copy.source = copy.source.with_kind(Desugaring::FromUseSiteTarget);
                let id = ExprId::new(self.arena.exprs.len() as u32);
                self.arena.exprs.push(copy);
                out.push(id);
            }
        }
        out
    }

    // ----------------------------------------------------------------------- type parameters

    /// `convertTypeParameters`.
    pub(crate) fn convert_type_parameters<N: KtTypeParameterListOwner>(&mut self, owner: N) -> Vec<DeclId> {
        let params = owner.type_parameters(self.t);
        params.into_iter().map(|p| self.extract_type_parameter(p)).collect()
    }

    /// `extractTypeParameter`.
    pub(crate) fn extract_type_parameter(&mut self, parameter: KtTypeParameter) -> DeclId {
        let t = self.t;
        let parameter_name = safe_name(parameter.name(t));
        let annotations = self.extract_annotations(parameter);
        let mut bounds = Vec::new();
        if let Some(extends_bound) = parameter.extends_bound(t) {
            bounds.push(self.to_fir_type(extends_bound));
        }
        let mut constraint_annotations = Vec::new();
        // `getStrictParentOfType<KtTypeParameterListOwner>()`: the owner of the parameter list.
        let owner = t.parent(parameter.0).filter(|p| t.kind(*p) == TYPE_PARAMETER_LIST).and_then(|l| t.parent(l));
        if let Some(owner) = owner {
            let constraints: Vec<KtTypeConstraint> = type_constraints_of(t, owner)
                .into_iter()
                .filter(|c| c.subject_type_parameter_name(t).map(|n| Name::identifier(n.referenced_name(t))) == Some(parameter_name))
                .collect();
            self.add_type_constraints(&constraints, &mut bounds, &mut constraint_annotations);
            // `addDefaultBoundIfNecessary`
            if bounds.is_empty() {
                bounds.push(self.type_ref(Source::NONE, TypeRefKind::ImplicitNullableAny));
            }
        }
        let mut modifiers = Modifiers::default();
        if parameter.has_modifier(t, REIFIED_KEYWORD) {
            modifiers.set(Modifiers::REIFIED);
        }
        let variance = match parameter.variance(t) {
            Variance::In => SemaVariance::In,
            Variance::Out => SemaVariance::Out,
            Variance::Invariant => SemaVariance::Invariant,
        };
        let source = self.src(parameter.0);
        self.decl(Decl {
            source,
            name: parameter_name,
            origin: DeclOrigin::Source,
            modifiers,
            annotations: annotations.into(),
            kind: DeclKind::TypeParameter(TypeParameterDecl {
                bounds,
                is_reified: parameter.has_modifier(t, REIFIED_KEYWORD),
                variance,
                constraint_annotations,
            }),
        })
    }

    /// `convertDanglingTypeParameters`: `where` constraints on names that are not declared type
    /// parameters.
    pub(crate) fn convert_dangling_type_parameters(&mut self, owner: NodeId) -> Vec<DeclId> {
        let t = self.t;
        let declared: Vec<Name> = type_parameters_of(t, owner).iter().filter_map(|p| p.name(t)).map(Name::identifier).collect();
        // `groupBy` keeps the first-occurrence order of the keys.
        let mut groups: Vec<(Name, Vec<KtTypeConstraint>)> = Vec::new();
        for c in type_constraints_of(t, owner) {
            let Some(subject) = c.subject_type_parameter_name(t) else { continue };
            let name = Name::identifier(subject.referenced_name(t));
            match groups.iter_mut().find(|(n, _)| *n == name) {
                Some((_, v)) => v.push(c),
                None => groups.push((name, vec![c])),
            }
        }
        let mut out = Vec::new();
        for (name, constraints) in groups {
            if declared.contains(&name) {
                continue;
            }
            let source = constraints[0]
                .subject_type_parameter_name(t)
                .map(|s| self.fake(s.0, Desugaring::DanglingTypeParameter))
                .unwrap_or(Source::NONE);
            let mut bounds = Vec::new();
            let mut constraint_annotations = Vec::new();
            self.add_type_constraints(&constraints, &mut bounds, &mut constraint_annotations);
            out.push(self.decl(Decl {
                source,
                name,
                origin: DeclOrigin::DanglingTypeParameter,
                modifiers: Modifiers::default(),
                annotations: Vec::new().into(),
                kind: DeclKind::TypeParameter(TypeParameterDecl {
                    bounds,
                    is_reified: false,
                    variance: SemaVariance::Invariant,
                    constraint_annotations,
                }),
            }));
        }
        out
    }

    /// `addTypeConstraints`.
    fn add_type_constraints(&mut self, constraints: &[KtTypeConstraint], bounds: &mut Vec<TypeRefId>, constraint_annotations: &mut Vec<ExprId>) {
        let t = self.t;
        for constraint in constraints {
            bounds.push(self.to_fir_or_error_type(constraint.bound_type_reference(t)));
            for entry in constraint.annotation_entries(t) {
                let id = self.visit_annotation_entry(entry);
                // `buildErrorAnnotationCall` with `AnnotationInWhereClause`.
                if let ExprKind::AnnotationCall { error, .. } = &mut self.e_mut(id).kind {
                    *error = Some(Box::new(Diagnostic::new(
                        DiagnosticKind::AnnotationInWhereClause,
                        "Type parameter annotations are not allowed inside where clauses",
                    )));
                }
                constraint_annotations.push(id);
            }
        }
    }
}

pub(crate) fn convert_use_site_target(t: ktrs_syntax::ast::AnnotationUseSiteTarget) -> AnnotationUseSiteTarget {
    use ktrs_syntax::ast::AnnotationUseSiteTarget as A;
    match t {
        A::All => AnnotationUseSiteTarget::All,
        A::Field => AnnotationUseSiteTarget::Field,
        A::File => AnnotationUseSiteTarget::File,
        A::Property => AnnotationUseSiteTarget::Property,
        A::PropertyGetter => AnnotationUseSiteTarget::PropertyGetter,
        A::PropertySetter => AnnotationUseSiteTarget::PropertySetter,
        A::Receiver => AnnotationUseSiteTarget::Receiver,
        A::ConstructorParameter => AnnotationUseSiteTarget::ConstructorParameter,
        A::SetterParameter => AnnotationUseSiteTarget::SetterParameter,
        A::PropertyDelegateField => AnnotationUseSiteTarget::PropertyDelegateField,
    }
}

/// `KtPsiUtil.safeName` / `nameAsSafeName`.
pub(crate) fn safe_name(name: Option<&str>) -> Name {
    match name {
        Some(n) => Name::identifier(n),
        None => *names::NO_NAME_PROVIDED_,
    }
}

fn type_parameters_of(t: &ktrs_syntax::SyntaxTree, owner: NodeId) -> Vec<KtTypeParameter> {
    KtElementTpOwner(owner).type_parameters(t)
}

fn type_constraints_of(t: &ktrs_syntax::SyntaxTree, owner: NodeId) -> Vec<KtTypeConstraint> {
    KtElementTpOwner(owner).type_constraints(t)
}

/// Any node with type parameter and constraint lists.
#[derive(Clone, Copy)]
struct KtElementTpOwner(NodeId);

impl AstNode for KtElementTpOwner {
    fn can_cast(_: ktrs_syntax::SyntaxKind) -> bool {
        true
    }
    fn node(self) -> NodeId {
        self.0
    }
    fn from_node_unchecked(node: NodeId) -> Self {
        KtElementTpOwner(node)
    }
}
impl KtTypeParameterListOwner for KtElementTpOwner {}
