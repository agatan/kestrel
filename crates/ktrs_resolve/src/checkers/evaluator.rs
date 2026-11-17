//! `FirExpressionEvaluator.evaluateExpression` at the checker stage (`calledOnCheckerStage`):
//! the result kind of evaluating a resolved expression as a compile-time constant, for
//! FirAnnotationExpressionChecker, FirConstPropertyChecker and the annotation parameter default
//! value check of FirAnnotationClassDeclarationChecker.
//!
//! Port of `EvaluationVisitor` of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/
//! expressions/FirExpressionEvaluator.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; it computes the result kind and source, and values only as far as they decide a kind
//! (division by zero, comparisons, `as`): arithmetic reuses the CONSTANT_EVALUATION evaluator
//! (`phases::annotations`). Where this port cannot decide (a value it does not compute, a
//! `const val` whose value the CONSTANT_EVALUATION phase did not produce, an unresolved callee,
//! IntrinsicConstEvaluation intrinsics), the expression counts as evaluated: the checkers then
//! report nothing, as for a constant. A `const val` without a value is re-evaluated from its
//! resolved initializer only within the checked session, so results do not depend on whether
//! the bodies of another session were resolved in this run.

use ktrs_sema::hir::{ClassKind, DeclKind, ExprId, ExprKind, Reference, ResolvedSymbol, Source, ThisOwner, TypeOperator};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ConstValue, Origin};
use ktrs_sema::typesystem::LanguageFeature;
use ktrs_sema::types::{TypeId, TypeKind};

use super::context::{CheckerContext, ExprNode};
use super::helpers::{fully_expanded, is_subtype_of};
use crate::phases::annotations as consts;

/// `FirEvaluatorResult.NotEvaluated` subclasses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failure {
    NotConst,
    ResolutionError,
    EnumNotConst,
    NotKClassLiteral,
    KClassLiteralOfTypeParameterError,
    NotConstValInConstExpression,
    ControlFlowNotSupported,
    DivisionByZero,
    TrimMarginBlankPrefix,
}

/// The `FirElement` an evaluation produced.
#[derive(Clone, Debug)]
pub enum Value {
    /// A `FirLiteralExpression`; `None` when this port does not compute the value.
    Literal(Option<ConstValue>),
    /// An enum entry access.
    EnumEntry(Name),
    /// A resolved callable reference (`::foo`), by callee name.
    CallableReference(Name),
    /// Anything else that is constant: qualifiers, class literals, annotations, arrays,
    /// `this` of objects, callee references.
    Other,
}

/// `FirEvaluatorResult`.
#[derive(Clone, Debug)]
pub enum Evaluation {
    Evaluated(Value),
    NotEvaluated(Failure, Source),
}

use Evaluation::{Evaluated, NotEvaluated};

/// A value this port does not compute (evaluated, no diagnostic).
const UNKNOWN: Evaluation = Evaluated(Value::Literal(None));

thread_local! {
    /// `visitedCallables`: `const val`s whose initializer is being evaluated on this thread.
    static VISITED: std::cell::RefCell<rustc_hash::FxHashSet<CallableSymbol>> = Default::default();
}

/// `FirExpressionEvaluator.evaluateExpression(expression, session)`; `None` when the expression
/// has no resolved type (`canBeEvaluated`).
pub fn evaluate_expression(ctx: &CheckerContext<'_>, e: ExprNode<'_>) -> Option<Evaluation> {
    e.ty()?;
    Some(Evaluator { ctx }.eval(e))
}

/// `isArrayOfOrArrayDotOfFunction`: `arrayOf`, `emptyArray`, the primitive and unsigned
/// `xxxArrayOf` functions of `kotlin` and the `Array.of` family.
pub fn is_array_of_function(c: CallableSymbol) -> bool {
    let id = &c.data().id;
    if id.package != FqName::parse("kotlin") {
        return false;
    }
    let n = id.name.as_str();
    match id.class {
        None => matches!(
            n,
            "arrayOf"
                | "emptyArray"
                | "booleanArrayOf"
                | "byteArrayOf"
                | "charArrayOf"
                | "doubleArrayOf"
                | "floatArrayOf"
                | "intArrayOf"
                | "longArrayOf"
                | "shortArrayOf"
                | "ubyteArrayOf"
                | "uintArrayOf"
                | "ulongArrayOf"
                | "ushortArrayOf"
        ),
        // `Array.of` / `IntArray.of` ... (companion members, CollectionLiterals).
        Some(_) => n == "of",
    }
}

/// The resolved callee of a call or access (`FirResolvedNamedReference`, incl. resolved
/// errors); `None` for unresolved references.
pub fn resolved_callee(callee: &Reference) -> Option<ResolvedSymbol> {
    match callee {
        Reference::ResolvedNamed { symbol, .. } => Some(*symbol),
        Reference::ResolvedError(e) => Some(e.symbol),
        _ => None,
    }
}

struct Evaluator<'c, 'a> {
    ctx: &'c CheckerContext<'a>,
}

impl<'a> Evaluator<'_, 'a> {
    fn intrinsic(&self) -> bool {
        self.ctx.language().supports(LanguageFeature::IntrinsicConstEvaluation)
    }

    /// The kinds of FirExpressionEvaluator before 2.5 (kotlinc 2.4.21): no local-property,
    /// control-flow, division-by-zero and `trimMargin` kinds.
    fn legacy(&self) -> bool {
        self.ctx.settings.compiler_before(2, 5)
    }

    fn not_evaluated(&self, f: Failure, source: Source) -> Evaluation {
        let legacy_kind = matches!(f, Failure::ControlFlowNotSupported | Failure::DivisionByZero | Failure::TrimMarginBlankPrefix);
        NotEvaluated(if legacy_kind && self.legacy() { Failure::NotConst } else { f }, source)
    }

    fn expanded(&self, t: TypeId) -> TypeId {
        fully_expanded(self.ctx, t.lower_bound_if_flexible())
    }

    fn type_class(&self, e: &ExprNode<'_>) -> Option<ClassId> {
        e.ty().and_then(|t| self.expanded(t).class_id())
    }

    /// `hasAllowedCompileTimeType`: primitives, unsigned types and `String` (non-null). Error
    /// expressions and types this port cannot classify (missing, integer literal types) pass.
    fn has_allowed_compile_time_type(&self, e: &ExprNode<'_>) -> bool {
        if matches!(e.expr.kind, ExprKind::Error { .. }) {
            return true;
        }
        let Some(t) = e.ty() else { return true };
        let t = self.expanded(t);
        match t.kind() {
            TypeKind::Class { class, nullable, .. } => {
                let ids = standard_class_ids();
                !nullable && (ids.is_primitive_type(*class) || ids.is_unsigned_type(*class) || *class == ids.string)
            }
            TypeKind::IntegerLiteral { .. } | TypeKind::Error { .. } => true,
            _ => false,
        }
    }

    fn is_unsigned(&self, e: &ExprNode<'_>) -> bool {
        self.type_class(e).is_some_and(|c| standard_class_ids().is_unsigned_type(c))
    }

    /// `evaluateOr<FirLiteralExpression>`: the literal value (`None`: not computed).
    fn literal(&self, e: ExprNode<'_>) -> Result<Option<ConstValue>, Evaluation> {
        match self.eval(e) {
            Evaluated(Value::Literal(v)) => Ok(v),
            Evaluated(_) => Err(NotEvaluated(Failure::NotConst, e.expr.source)),
            failed => Err(failed),
        }
    }

    /// `evaluateOr<FirElement>`: only failures matter.
    fn check(&self, e: ExprNode<'_>) -> Result<Value, Evaluation> {
        match self.eval(e) {
            Evaluated(v) => Ok(v),
            failed => Err(failed),
        }
    }

    fn eval(&self, e: ExprNode<'_>) -> Evaluation {
        let source = e.expr.source;
        match &e.expr.kind {
            ExprKind::Error { .. } => NotEvaluated(Failure::ResolutionError, source),
            ExprKind::Literal { kind, value, .. } => {
                // Without the unsigned classes on the classpath, FIR resolves an unsigned literal
                // to an error expression (UNSIGNED_LITERAL_WITHOUT_DECLARATIONS_ON_CLASSPATH).
                if self.is_unsigned(&e) && e.ty().is_some_and(|t| super::helpers::class_symbol(self.ctx, t).is_none()) {
                    return NotEvaluated(Failure::ResolutionError, source);
                }
                let expected = self.type_class(&e);
                Evaluated(Value::Literal(consts::literal(*kind, value, expected)))
            }
            ExprKind::QualifiedAccess { callee, resolved, .. } => match callee {
                Reference::BoundThis(b) => match b.bound {
                    Some(ThisOwner::Class(c)) if self.ctx.r.class_kind(c) == Some(ClassKind::Object) => Evaluated(Value::Other),
                    Some(_) => NotEvaluated(Failure::NotConst, source),
                    None => NotEvaluated(Failure::ResolutionError, source),
                },
                _ => match resolved_callee(callee) {
                    Some(ResolvedSymbol::Callable(c)) => self.property_access(e, c, resolved.as_deref()),
                    // `toResolvedCallableSymbol()` is null.
                    _ => NotEvaluated(Failure::ResolutionError, source),
                },
            },
            ExprKind::CallableReference { callee, resolved, .. } => {
                let Some(symbol) = resolved_callee(callee) else { return UNKNOWN };
                // KFunction / KProperty types: the receiver must be constant.
                if e.ty().and_then(|t| self.expanded(t).class_id()).is_some_and(|c| c.package() == FqName::parse("kotlin.reflect")) {
                    if let Some(r) = resolved.as_ref().and_then(|r| r.dispatch_receiver) {
                        if let Err(f) = self.check(e.at(r)) {
                            return f;
                        }
                    }
                }
                Evaluated(match symbol {
                    ResolvedSymbol::Callable(c) => Value::CallableReference(if c.kind() == CallableKind::Constructor { Name::new("<init>") } else { c.name() }),
                    _ => Value::Other,
                })
            }
            ExprKind::ResolvedQualifier(_) => Evaluated(Value::Other),
            ExprKind::When { .. } => self.not_evaluated(Failure::ControlFlowNotSupported, source),
            ExprKind::GetClass { argument } => self.get_class(e, e.at(*argument)),
            ExprKind::CollectionLiteral { elements } => {
                for el in elements {
                    if let Err(f) = self.check(e.at(*el)) {
                        return f;
                    }
                }
                Evaluated(Value::Other)
            }
            ExprKind::Call { callee, resolved, arguments, .. } => {
                // `getExpandedType().classId == KClass`.
                if self.type_class(&e) == Some(standard_class_ids().kclass) {
                    return NotEvaluated(Failure::NotKClassLiteral, source);
                }
                let Some(symbol) = resolved_callee(callee) else {
                    // An unresolved callee (`FirErrorNamedReference`) is not constant; a candidate
                    // that was not completed is not decided here.
                    return match callee {
                        Reference::ConeError { .. } | Reference::Error { .. } => NotEvaluated(Failure::NotConst, source),
                        _ => UNKNOWN,
                    };
                };
                let ResolvedSymbol::Callable(c) = symbol else { return NotEvaluated(Failure::NotConst, source) };
                let args: Vec<ExprNode<'_>> = arguments.iter().map(|a| e.at(a.expr)).collect();
                match c.kind() {
                    CallableKind::Function => self.named_function(e, c, resolved.as_deref(), &args),
                    CallableKind::Constructor => self.constructor_call(e, &args),
                    _ => NotEvaluated(Failure::NotConst, source),
                }
            }
            ExprKind::IntegerLiteralOperatorCall { call } => self.eval(e.at(*call)),
            ExprKind::Comparison { op, compare_to_call } => {
                let sign = match self.literal(e.at(*compare_to_call)) {
                    Ok(Some(ConstValue::Int(s))) => s,
                    Ok(None) => return UNKNOWN,
                    Ok(Some(_)) => return NotEvaluated(Failure::NotConst, source),
                    Err(f) => return f,
                };
                use ktrs_sema::hir::ComparisonOperator as Op;
                Evaluated(Value::Literal(Some(ConstValue::Bool(match op {
                    Op::Lt => sign < 0,
                    Op::LtEq => sign <= 0,
                    Op::Gt => sign > 0,
                    Op::GtEq => sign >= 0,
                }))))
            }
            ExprKind::Equality { op, left, right } => {
                use ktrs_sema::hir::EqualityOperator as Op;
                if matches!(op, Op::Identity | Op::NotIdentity) {
                    return NotEvaluated(Failure::NotConst, source);
                }
                let mut values = Vec::with_capacity(2);
                for x in [*left, *right] {
                    let x = e.at(x);
                    if !self.has_allowed_compile_time_type(&x) || (!self.intrinsic() && self.is_unsigned(&x)) {
                        return NotEvaluated(Failure::NotConst, x.expr.source);
                    }
                    match self.literal(x) {
                        Ok(v) => values.push(v),
                        Err(f) => return f,
                    }
                }
                let (Some(a), Some(b)) = (&values[0], &values[1]) else { return UNKNOWN };
                match consts::const_equals(a, b) {
                    Some(eq) => Evaluated(Value::Literal(Some(ConstValue::Bool(eq == matches!(op, Op::Eq))))),
                    None => UNKNOWN,
                }
            }
            ExprKind::BooleanOperator { is_and, left, right } => {
                let (l, r) = (e.at(*left), e.at(*right));
                for x in [&l, &r] {
                    if x.ty().is_some_and(|t| self.expanded(t).class_id().is_some_and(|c| c != standard_class_ids().boolean)) {
                        return NotEvaluated(Failure::NotConst, x.expr.source);
                    }
                }
                let a = match self.literal(l) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                let b = match self.literal(r) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                match (a, b) {
                    (Some(ConstValue::Bool(a)), Some(ConstValue::Bool(b))) => Evaluated(Value::Literal(Some(ConstValue::Bool(if *is_and { a && b } else { a || b })))),
                    (Some(v), _) if !matches!(v, ConstValue::Bool(_)) => NotEvaluated(Failure::NotConst, l.expr.source),
                    (_, Some(v)) if !matches!(v, ConstValue::Bool(_)) => NotEvaluated(Failure::NotConst, r.expr.source),
                    _ => UNKNOWN,
                }
            }
            ExprKind::StringConcatenation { arguments, .. } => {
                let mut s = Some(String::new());
                for a in arguments {
                    let a = e.at(*a);
                    let null = super::helpers::is_null_literal(&a);
                    if !null && !self.has_allowed_compile_time_type(&a) {
                        return NotEvaluated(Failure::NotConst, a.expr.source);
                    }
                    match self.literal(a) {
                        Ok(v) => match (s.as_mut(), v.as_ref().and_then(consts::to_string)) {
                            (Some(acc), Some(part)) => acc.push_str(&part),
                            _ => s = None,
                        },
                        Err(f) => return f,
                    }
                }
                Evaluated(Value::Literal(s.map(|s| ConstValue::String(s.into()))))
            }
            ExprKind::TypeOperator { op, argument, .. } => {
                if *op != TypeOperator::As {
                    return NotEvaluated(Failure::NotConst, source);
                }
                let arg = e.at(*argument);
                let v = match self.literal(arg) {
                    Ok(v) => v,
                    Err(f) => return f,
                };
                match (arg.ty(), e.ty()) {
                    (Some(from), Some(to)) if !is_subtype_of(self.ctx, from, to) => NotEvaluated(Failure::NotConst, source),
                    _ => Evaluated(Value::Literal(v)),
                }
            }
            // `FirSmartCastExpression` (visitElement upstream) and nodes this port does not
            // classify: no decision.
            ExprKind::SmartCast { .. } | ExprKind::Stub | ExprKind::VarargArguments { .. } => UNKNOWN,
            ExprKind::Block { statements } if statements.len() == 1 => match statements[0] {
                ktrs_sema::hir::Stmt::Expr(x) => self.eval(e.at(x)),
                _ => NotEvaluated(Failure::NotConst, source),
            },
            _ => NotEvaluated(Failure::NotConst, source),
        }
    }

    /// `visitGetClassCall`.
    fn get_class(&self, e: ExprNode<'_>, argument: ExprNode<'_>) -> Evaluation {
        if matches!(argument.expr.kind, ExprKind::ResolvedReifiedParameterReference { .. }) {
            return NotEvaluated(Failure::KClassLiteralOfTypeParameterError, e.expr.source);
        }
        let mut t = argument.ty().map(|t| self.expanded(t));
        let is_error = t.is_none_or(|t| t.is_error());
        if !is_error {
            while let Some(x) = t.filter(|x| x.class_id() == Some(standard_class_ids().array)) {
                match x.type_arguments().first().and_then(|p| p.type_or_none()) {
                    Some(inner) => t = Some(self.expanded(inner)),
                    None => break,
                }
            }
        }
        if t.is_some_and(|t| matches!(t.kind(), TypeKind::TypeParameter { .. })) {
            return NotEvaluated(Failure::KClassLiteralOfTypeParameterError, e.expr.source);
        }
        if is_error || matches!(argument.expr.kind, ExprKind::ResolvedQualifier(_)) {
            Evaluated(Value::Other)
        } else {
            NotEvaluated(Failure::NotKClassLiteral, e.expr.source)
        }
    }

    /// `visitPropertyAccessExpression`.
    fn property_access(&self, e: ExprNode<'_>, c: CallableSymbol, resolved: Option<&ktrs_sema::hir::ResolvedAccess>) -> Evaluation {
        let source = e.expr.source;
        match c.kind() {
            CallableKind::EnumEntry => Evaluated(Value::EnumEntry(c.name())),
            CallableKind::Field => {
                let st = crate::checkers::symbol_renderer::callable_status(self.ctx.r, c);
                if !st.has(sf::STATIC) || st.modality != ktrs_sema::hir::Modality::Final {
                    return NotEvaluated(Failure::NotConst, source);
                }
                match constant(c) {
                    Some(v) => Evaluated(Value::Literal(Some(consts::convert(v, self.type_class(&e))))),
                    // A Java source constant the Java evaluator did not compute.
                    None if is_java_source(c) => UNKNOWN,
                    None => NotEvaluated(Failure::NotConst, source),
                }
            }
            CallableKind::Property | CallableKind::SyntheticProperty | CallableKind::LocalVariable => {
                if let Some(f) = self.validate(e, c, resolved) {
                    return f;
                }
                if self.is_compile_time_builtin_property(c) {
                    return self.builtin_property(e, c, resolved);
                }
                if is_const(self.ctx, c) {
                    if let Some(v) = crate::phases::annotations::const_value(self.ctx.r, c) {
                        return Evaluated(Value::Literal(Some(consts::convert(v, self.type_class(&e)))));
                    }
                    return self.const_initializer(c, source);
                }
                NotEvaluated(Failure::NotConst, source)
            }
            _ => NotEvaluated(Failure::NotConst, source),
        }
    }

    /// `evaluateWithSourceCopy(propertySymbol.resolvedInitializer)` for a `const val` without a
    /// value: the failure of its initializer, on the access. Only for `const val`s of the
    /// checked session, whose initializers are always resolved with it (otherwise the result
    /// would depend on which sessions a run analyzes); others count as evaluated.
    fn const_initializer(&self, c: CallableSymbol, source: Source) -> Evaluation {
        let Origin::Source { session, file, decl } = c.data().origin else { return UNKNOWN };
        if session != self.ctx.session {
            return UNKNOWN;
        }
        let DeclKind::Property(p) = &self.ctx.r.hir_file(file).decl(decl).kind else { return UNKNOWN };
        let Some(code) = p.initializer else { return UNKNOWN };
        let Some(b) = self.ctx.bodies.phase().and_then(|ph| ph.resolved(file, code.body)) else { return UNKNOWN };
        if !VISITED.with(|v| v.borrow_mut().insert(c)) {
            return NotEvaluated(Failure::NotConst, source);
        }
        let result = self.eval(ExprNode::new(super::context::Arena::Body(code.body, &b.arena), b.root));
        VISITED.with(|v| v.borrow_mut().remove(&c));
        match result {
            Evaluated(_) => UNKNOWN,
            NotEvaluated(Failure::ResolutionError, _) => NotEvaluated(Failure::ResolutionError, source),
            NotEvaluated(f, _) => NotEvaluated(f, source),
        }
    }

    /// `validate(propertySymbol, propertyAccessExpression)`.
    fn validate(&self, e: ExprNode<'_>, c: CallableSymbol, resolved: Option<&ktrs_sema::hir::ResolvedAccess>) -> Option<Evaluation> {
        let source = e.expr.source;
        let Some(rt) = c.data().return_type.get().copied() else { return Some(NotEvaluated(Failure::NotConst, source)) };
        if super::helpers::class_symbol(self.ctx, rt).is_some_and(|k| self.ctx.r.class_kind(k) == Some(ClassKind::EnumClass)) {
            return Some(NotEvaluated(Failure::EnumNotConst, source));
        }
        if c.kind() == CallableKind::LocalVariable {
            // kotlinc 2.4: a local `val` is a non-constant expression.
            let f = if self.legacy() { Failure::NotConst } else { Failure::NotConstValInConstExpression };
            return Some(NotEvaluated(f, source));
        }
        if self.type_class(&e) == Some(standard_class_ids().kclass) {
            return Some(NotEvaluated(Failure::NotKClassLiteral, source));
        }
        if self.is_compile_time_builtin_property(c) {
            return None;
        }
        if is_const(self.ctx, c) {
            let receivers: Vec<_> = resolved.map(|r| [r.dispatch_receiver, r.extension_receiver].into_iter().flatten().collect()).unwrap_or_default();
            if receivers.len() == 2 {
                return Some(NotEvaluated(Failure::NotConst, source));
            }
            for r in receivers {
                if let Err(f) = self.check(e.at(r)) {
                    return Some(f);
                }
            }
            return None;
        }
        Some(match initializer_kind(self.ctx, c) {
            Some(InitializerKind::Literal) if !is_var(self.ctx, c) => NotEvaluated(Failure::NotConstValInConstExpression, source),
            Some(InitializerKind::GetClass) => NotEvaluated(Failure::NotKClassLiteral, source),
            _ => NotEvaluated(Failure::NotConst, source),
        })
    }

    /// `isCompileTimeBuiltinProperty`.
    fn is_compile_time_builtin_property(&self, c: CallableSymbol) -> bool {
        let ids = standard_class_ids();
        let receiver = c.data().dispatch_class.or_else(|| crate::calls::symbol_utils::receiver_type(c).and_then(|t| self.expanded(t).class_id()));
        let Some(receiver) = receiver else { return false };
        let name = c.name();
        if self.intrinsic() {
            if name.as_str() == "name" && is_enum_or_kcallable_name(c) {
                return true;
            }
        }
        match name.as_str() {
            "length" => receiver == ids.string,
            "code" => receiver == ids.char,
            _ => false,
        }
    }

    /// The `String.length` / `Char.code` / `Enum.name` / `KCallable.name` branch.
    fn builtin_property(&self, e: ExprNode<'_>, c: CallableSymbol, resolved: Option<&ktrs_sema::hir::ResolvedAccess>) -> Evaluation {
        let source = e.expr.source;
        let receiver = resolved.and_then(|r| r.dispatch_receiver.or(r.extension_receiver));
        let Some(receiver) = receiver else { return NotEvaluated(Failure::NotConst, source) };
        let receiver = e.at(receiver);
        if c.name().as_str() == "name" {
            return match self.check(receiver) {
                Ok(Value::EnumEntry(n) | Value::CallableReference(n)) => Evaluated(Value::Literal(Some(ConstValue::String(n.as_str().into())))),
                Ok(_) => NotEvaluated(Failure::NotConst, source),
                Err(f) => f,
            };
        }
        match self.literal(receiver) {
            Ok(Some(ConstValue::String(s))) if c.name().as_str() == "length" => Evaluated(Value::Literal(Some(ConstValue::Int(s.encode_utf16().count() as i32)))),
            Ok(Some(ConstValue::Char(ch))) => Evaluated(Value::Literal(Some(ConstValue::Int(ch as i32)))),
            Ok(_) => UNKNOWN,
            Err(f) => f,
        }
    }

    /// `visitNamedFunction`.
    fn named_function(&self, e: ExprNode<'_>, c: CallableSymbol, resolved: Option<&ktrs_sema::hir::ResolvedAccess>, args: &[ExprNode<'_>]) -> Evaluation {
        let source = e.expr.source;
        if is_array_of_function(c) {
            // `visitArrayOfCall` (spread elements are evaluated as their array).
            for a in args {
                if let Err(f) = self.check(*a) {
                    return f;
                }
            }
            return Evaluated(Value::Other);
        }
        let receivers: Vec<ExprId> = resolved.map(|r| [r.dispatch_receiver, r.extension_receiver].into_iter().flatten().collect()).unwrap_or_default();
        match self.compile_time_builtin_call(c, receivers.first().map(|r| e.at(*r))) {
            Builtin::No => return NotEvaluated(Failure::NotConst, source),
            Builtin::Yes | Builtin::Intrinsic => {}
        }
        let mut values = Vec::new();
        for x in receivers.iter().map(|r| e.at(*r)).chain(args.iter().copied()) {
            if !self.has_allowed_compile_time_type(&x) {
                return NotEvaluated(Failure::NotConst, x.expr.source);
            }
            match self.literal(x) {
                Ok(v) => values.push(v),
                Err(f) => return f,
            }
        }
        let name = c.name();
        let result = match values.as_slice() {
            [Some(ConstValue::Null), ..] | [_, Some(ConstValue::Null)] => return NotEvaluated(Failure::NotConst, source),
            [a] => a.clone().and_then(|a| consts::evaluate_operator(name.as_str(), a, None)),
            [a, b] => {
                if c.data().id.package == FqName::parse("kotlin") && matches!(name.as_str(), "div" | "rem" | "mod" | "floorDiv") {
                    let integral = |v: &Option<ConstValue>| !matches!(v, Some(ConstValue::Float(_) | ConstValue::Double(_)));
                    if integral(a) && integral(b) && b.as_ref().is_some_and(is_zero) {
                        return self.not_evaluated(Failure::DivisionByZero, source);
                    }
                }
                if name.as_str() == "trimMargin" && matches!(b, Some(ConstValue::String(s)) if s.trim().is_empty()) {
                    return self.not_evaluated(Failure::TrimMarginBlankPrefix, source);
                }
                match (a, b) {
                    (Some(a), Some(b)) => consts::evaluate_operator(name.as_str(), a.clone(), Some(b.clone())),
                    _ => None,
                }
            }
            _ => return NotEvaluated(Failure::NotConst, source),
        };
        // `adjustTypeAndConvertToResult`: the call's type must be a constant type.
        if let Some(class) = self.type_class(&e) {
            let ids = standard_class_ids();
            if !(ids.is_primitive_type(class) || ids.is_unsigned_type(class) || class == ids.string) {
                return NotEvaluated(Failure::NotConst, source);
            }
        }
        Evaluated(Value::Literal(result.map(|v| consts::convert(v, self.type_class(&e)))))
    }

    /// `isCompileTimeBuiltinCall`.
    fn compile_time_builtin_call(&self, c: CallableSymbol, dispatch_receiver: Option<ExprNode<'_>>) -> Builtin {
        let id = &c.data().id;
        let kotlin = FqName::parse("kotlin");
        if !id.package.starts_with(kotlin) {
            return Builtin::No;
        }
        let name = id.name.as_str();
        if self.intrinsic() {
            // `canEvalOp` over the builtin operation map: members of the constant types and
            // the top-level functions of `kotlin`, `kotlin.text` and `kotlin.experimental`
            // with the names of its entries.
            let ids = standard_class_ids();
            let owner_ok = match id.class {
                Some(k) => ids.is_primitive_type(k) || ids.is_unsigned_type(k) || k == ids.string,
                None => ["kotlin", "kotlin.text", "kotlin.experimental"].iter().any(|p| id.package == FqName::parse(p)),
            };
            return if owner_ok && INTRINSIC_NAMES.contains(&name) { Builtin::Intrinsic } else { Builtin::No };
        }
        if id.package != kotlin {
            return Builtin::No;
        }
        let receiver = dispatch_receiver.and_then(|r| self.type_class(&r));
        if receiver.is_some_and(|r| standard_class_ids().is_unsigned_type(r)) {
            return Builtin::No;
        }
        let simple = matches!(
            name,
            "plus" | "minus" | "times" | "div" | "rem" | "unaryPlus" | "unaryMinus" | "not" | "inv" | "and" | "or" | "xor" | "shl" | "shr" | "ushr" | "compareTo"
        );
        let extension = matches!(name, "floorDiv" | "mod" | "code");
        let conversion = matches!(name, "toString" | "toDouble" | "toFloat" | "toLong" | "toInt" | "toShort" | "toByte" | "toChar");
        if simple || extension || conversion || (name == "get" && receiver == Some(standard_class_ids().string)) {
            Builtin::Yes
        } else {
            Builtin::No
        }
    }

    /// `visitConstructorCall`.
    fn constructor_call(&self, e: ExprNode<'_>, args: &[ExprNode<'_>]) -> Evaluation {
        let source = e.expr.source;
        let Some(t) = e.ty().map(|t| self.expanded(t)) else { return UNKNOWN };
        let Some(class) = t.class_id() else { return UNKNOWN };
        let is_annotation = self.ctx.r.class_like(self.ctx.session, class).is_some_and(|k| self.ctx.r.class_kind(k) == Some(ClassKind::AnnotationClass));
        if is_annotation {
            for a in args {
                if let Err(f) = self.check(*a) {
                    return f;
                }
            }
            return Evaluated(Value::Other);
        }
        if standard_class_ids().is_unsigned_type(class) {
            return match args.first().map(|a| self.literal(*a)) {
                Some(Err(f)) => f,
                _ => UNKNOWN,
            };
        }
        NotEvaluated(Failure::NotConst, source)
    }
}

enum Builtin {
    No,
    Yes,
    /// An IntrinsicConstEvaluation operation (value not computed when unsupported here).
    Intrinsic,
}

/// Function names of `OperationsMapGenerated` (`canEvalOp`).
const INTRINSIC_NAMES: &[&str] = &[
    "plus", "minus", "times", "div", "rem", "mod", "floorDiv", "compareTo", "equals", "toString", "and", "or", "xor", "inv", "shl", "shr", "ushr", "not",
    "unaryPlus", "unaryMinus", "inc", "dec", "toByte", "toShort", "toInt", "toLong", "toFloat", "toDouble", "toChar", "toUByte", "toUShort", "toUInt",
    "toULong", "code", "get", "trim", "trimStart", "trimEnd", "trimIndent", "trimMargin", "uppercase", "lowercase",
];

fn is_zero(v: &ConstValue) -> bool {
    use ConstValue as C;
    matches!(v, C::Byte(0) | C::Short(0) | C::Int(0) | C::Long(0) | C::Char(0) | C::UByte(0) | C::UShort(0) | C::UInt(0) | C::ULong(0))
}

/// `callableId.isEnumName || callableId.isKCallableName` (after `unwrapFakeOverrides`).
fn is_enum_or_kcallable_name(c: CallableSymbol) -> bool {
    let mut c = c;
    while let Some(o) = c.data().original {
        c = o;
    }
    let id = &c.data().id;
    let ids = standard_class_ids();
    id.class == Some(ids.enum_) || id.class.is_some_and(|k| k.package() == FqName::parse("kotlin.reflect") && k.short_name().as_str() == "KCallable")
}

/// `CallableData::constant` of a symbol or the symbol it was copied from.
fn constant(c: CallableSymbol) -> Option<ConstValue> {
    let mut c = c;
    loop {
        if let Some(Some(v)) = c.data().constant.get() {
            return Some((**v).clone());
        }
        c = c.data().original?;
    }
}

fn is_java_source(c: CallableSymbol) -> bool {
    let mut c = c;
    loop {
        if matches!(c.data().origin, Origin::JavaSource { .. }) {
            return true;
        }
        match c.data().original {
            Some(o) => c = o,
            None => return false,
        }
    }
}

fn is_const(ctx: &CheckerContext<'_>, c: CallableSymbol) -> bool {
    crate::checkers::symbol_renderer::callable_status(ctx.r, c).has(sf::CONST)
}

fn is_var(ctx: &CheckerContext<'_>, c: CallableSymbol) -> bool {
    crate::checkers::symbol_renderer::callable_status(ctx.r, c).has(sf::IS_VAR)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InitializerKind {
    Literal,
    GetClass,
    Other,
}

/// The kind of `propertySymbol.resolvedInitializer` (literal, class literal, other) of a source
/// property: the root of the resolved initializer, or of the raw one while it is not released
/// (a session whose bodies this run does not resolve); the root kinds agree.
fn initializer_kind(ctx: &CheckerContext<'_>, c: CallableSymbol) -> Option<InitializerKind> {
    let mut c = c;
    while let Some(o) = c.data().original {
        c = o;
    }
    let kind = |k: &ExprKind| match k {
        ExprKind::Literal { .. } => InitializerKind::Literal,
        ExprKind::GetClass { .. } => InitializerKind::GetClass,
        _ => InitializerKind::Other,
    };
    let phase = ctx.bodies.phase();
    match c.data().origin {
        Origin::Source { file, decl, .. } => {
            let hir = ctx.r.hir_file(file);
            let DeclKind::Property(p) = &hir.decl(decl).kind else { return None };
            let code = p.initializer?;
            if let Some(b) = phase.and_then(|ph| ph.resolved(file, code.body)) {
                return Some(kind(&b.arena.expr(b.root).kind));
            }
            if hir.bodies.is_released(code.body) {
                return None;
            }
            Some(kind(&hir.body(code.body).expr(code.root).kind))
        }
        Origin::Local { file, body, decl, .. } => {
            let b = phase?.resolved(file, body)?;
            let DeclKind::Property(p) = &b.arena.decl(decl).kind else { return None };
            Some(kind(&b.arena.expr(p.initializer?.root).kind))
        }
        _ => None,
    }
}

/// The node an annotation argument stands for: an error expression's wrapped expression.
pub fn unwrap_error_expression<'a>(e: ExprNode<'a>) -> ExprNode<'a> {
    match &e.expr.kind {
        ExprKind::Error { expression: Some(x), .. } => e.at(*x),
        _ => e,
    }
}
