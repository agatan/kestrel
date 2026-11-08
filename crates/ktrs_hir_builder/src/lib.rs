//! Raw HIR builder: converts the lossless CST of a Kotlin file into [`HirFile`].
//!
//! Port of compiler/fir/raw-fir/psi2fir/src/org/jetbrains/kotlin/fir/builder/PsiRawFirBuilder.kt
//! and compiler/fir/raw-fir/raw-fir.common/src/org/jetbrains/kotlin/fir/builder/
//! {AbstractRawFirBuilder.kt, ConversionUtils.kt, Context.kt, Destructuring.kt} from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream function names are kept (snake_case) so that the code can be diffed against the
//! Kotlin sources. The structural differences are:
//! - FIR builders mutate nodes after creation (`replaceSelector`, `replaceExplicitReceiver`, ...);
//!   here nodes live in arenas and are patched in place by id.
//! - Function and loop targets are bound when the target is created: the declaration or loop
//!   expression id is reserved before its body is built.
//! - Every non-local executable body gets its own [`Body`] arena (see `Builder::with_body`).
//! - Script (`.kts`), REPL snippet and code fragment conversion and the IDE lazy body mode are
//!   not ported.

mod declarations;
pub mod dump;
mod expressions;
mod literals;
mod types;

use ktrs_sema::hir::*;
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_syntax::{NodeId, SyntaxTree};
use rustc_hash::FxHashMap;

pub use dump::{hir_dump, hir_dump_with_sources};

/// Builds the raw HIR of a parsed `.kt` file.
pub fn build_file(tree: &SyntaxTree, file_id: FileId) -> HirFile {
    build_file_with(tree, file_id, LanguageSettings::default())
}

/// Builds the raw HIR with explicit language settings.
pub fn build_file_with(tree: &SyntaxTree, file_id: FileId, settings: LanguageSettings) -> HirFile {
    let mut b = Builder::new(tree, settings);
    b.visit_kt_file(file_id)
}

/// The `LanguageFeature`s consulted by the raw builder. Defaults are those of Kotlin 2.3.
#[derive(Clone, Copy, Debug)]
pub struct LanguageSettings {
    /// `ParseLambdaWithSuspendModifier` (since 2.3): `suspend { }` is a suspend lambda.
    pub parse_lambda_with_suspend_modifier: bool,
    /// `ForbidParenthesizedLhsInAssignments` (not enabled by default).
    pub forbid_parenthesized_lhs_in_assignments: bool,
    /// `EnableNameBasedDestructuringShortForm` (not enabled by default).
    pub enable_name_based_destructuring_short_form: bool,
}

impl Default for LanguageSettings {
    fn default() -> Self {
        LanguageSettings {
            parse_lambda_with_suspend_modifier: true,
            forbid_parenthesized_lhs_in_assignments: false,
            enable_name_based_destructuring_short_form: false,
        }
    }
}

// ------------------------------------------------------------------------------- arenas

/// Which arena a node lives in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ArenaKey {
    File,
    Body(BodyId),
}

/// A declaration together with the arena it lives in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct DeclLoc {
    pub key: ArenaKey,
    pub id: DeclId,
}

/// A type reference together with the arena it lives in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct TypeRefLoc {
    pub key: ArenaKey,
    pub id: TypeRefId,
}

/// Result of converting a CST element (`FirElement`): an expression-like statement or a
/// declaration.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Fir {
    Expr(ExprId),
    Decl(DeclId),
}

impl Fir {
    pub fn stmt(self) -> Stmt {
        match self {
            Fir::Expr(e) => Stmt::Expr(e),
            Fir::Decl(d) => Stmt::Decl(d),
        }
    }
}

// ------------------------------------------------------------------------------- context

/// `FirFunctionTarget`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FunctionTarget {
    pub label_name: Option<Name>,
    pub is_lambda: bool,
    /// Lambdas and anonymous functions (`fun() {}`): returns target `ReturnTarget::AnonymousFunction`.
    pub is_anonymous: bool,
    pub decl: DeclLoc,
}

/// `FirLoopTarget`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LoopTargetEntry {
    pub label_name: Option<Name>,
    pub key: ArenaKey,
    pub loop_expr: ExprId,
}

/// Port of `Context` (raw-fir.common/.../Context.kt).
pub(crate) struct Context {
    pub package_fq_name: FqName,
    pub class_name: FqName,
    pub in_local_context: bool,
    pub class_name_before_local_context: FqName,
    pub fir_function_targets: Vec<FunctionTarget>,
    pub callee_names_for_lambda: Vec<Option<Name>>,
    pub fir_labels: Vec<Label>,
    /// `firLabelUserNode`: the CST node allowed to claim the last label.
    pub fir_label_user_node: Option<NodeId>,
    pub fir_loop_targets: Vec<LoopTargetEntry>,
    /// `capturedTypeParameters`: (isInnerOrLocal, type parameters).
    pub captured_type_parameters: Vec<(bool, Vec<DeclLoc>)>,
    pub array_set_argument: FxHashMap<NodeId, ExprId>,
    /// `dispatchReceiverTypesStack` (class ids of the self types).
    pub dispatch_receiver_types_stack: Vec<ClassId>,
    pub container_is_expect: bool,
    /// Depth of the container symbol stack (`_containerSymbolStack.size`).
    pub container_depth: u32,
    /// `currentCompanionBlockOwnerOrNull` as a container depth.
    pub current_companion_block_owner: Option<u32>,
}

impl Context {
    fn new() -> Context {
        Context {
            package_fq_name: FqName::ROOT,
            class_name: FqName::ROOT,
            in_local_context: false,
            class_name_before_local_context: FqName::ROOT,
            fir_function_targets: Vec::new(),
            callee_names_for_lambda: Vec::new(),
            fir_labels: Vec::new(),
            fir_label_user_node: None,
            fir_loop_targets: Vec::new(),
            captured_type_parameters: Vec::new(),
            array_set_argument: FxHashMap::default(),
            dispatch_receiver_types_stack: Vec::new(),
            container_is_expect: false,
            container_depth: 0,
            current_companion_block_owner: None,
        }
    }

    /// `currentClassId`.
    pub fn current_class_id(&self, local_package: FqName) -> ClassId {
        if self.in_local_context {
            ClassId::new(local_package, self.class_name, true)
        } else {
            ClassId::new(self.package_fq_name, self.class_name, false)
        }
    }

    /// `getLastLabel(currentNode)`.
    pub fn get_last_label(&self, current_node: NodeId) -> Option<Label> {
        if self.fir_label_user_node == Some(current_node) {
            self.fir_labels.last().copied()
        } else {
            None
        }
    }

    /// `forwardLabelUsagePermission`.
    pub fn forward_label_usage_permission(&mut self, current_user_node: NodeId, new_user_node: Option<NodeId>) {
        if self.fir_label_user_node == Some(current_user_node) {
            self.fir_label_user_node = new_user_node;
        }
    }
}

/// Class ids of the builtin types the raw builder references.
pub(crate) struct Builtins {
    pub any: ClassId,
    pub unit: ClassId,
    pub nothing: ClassId,
    pub enum_: ClassId,
    pub annotation: ClassId,
    pub rich_error: ClassId,
    pub array: ClassId,
    pub string: ClassId,
    pub enum_entries: ClassId,
    /// `CallableId.PACKAGE_FQ_NAME_FOR_LOCAL` (`<local>`).
    pub local_package: FqName,
}

impl Builtins {
    fn new() -> Builtins {
        Builtins {
            any: ClassId::from_string("kotlin/Any"),
            unit: ClassId::from_string("kotlin/Unit"),
            nothing: ClassId::from_string("kotlin/Nothing"),
            enum_: ClassId::from_string("kotlin/Enum"),
            annotation: ClassId::from_string("kotlin/Annotation"),
            rich_error: ClassId::from_string("kotlin/Error"),
            array: ClassId::from_string("kotlin/Array"),
            string: ClassId::from_string("kotlin/String"),
            enum_entries: ClassId::from_string("kotlin/enums/EnumEntries"),
            local_package: FqName::ROOT.child(*names::LOCAL_),
        }
    }
}

/// Names used by the raw builder (`SpecialNames`, `OperatorNameConventions`, ...).
pub(crate) mod names {
    use ktrs_sema::name::Name;
    use std::sync::LazyLock;

    macro_rules! names {
        ($($id:ident = $s:literal,)*) => {
            $(pub static $id: LazyLock<Name> = LazyLock::new(|| Name::new($s));)*
        };
    }
    names! {
        NO_NAME_PROVIDED_ = "<no name provided>",
        ANONYMOUS_ = "<anonymous>",
        INIT_ = "<init>",
        UNARY_ = "<unary>",
        WHEN_SUBJECT = "<when-subject>",
        ITERATOR_VAR = "<iterator>",
        DESTRUCT_ = "<destruct>",
        LOCAL_ = "<local>",
        UNDERSCORE_FOR_UNUSED_VAR = "<unused var>",
        IMPLICIT_SET_PARAMETER = "<set-?>",
        ARRAY_ = "<array>",
        NO_ANNOTATION_NAME = "<no-annotation-name>",
        BACKING_FIELD = "field",
        DEFAULT_VALUE_PARAMETER = "value",
        INVOKE = "invoke",
        ITERATOR = "iterator",
        NEXT = "next",
        HAS_NEXT = "hasNext",
        GET = "get",
        SET = "set",
        CONTAINS = "contains",
        COMPARE_TO = "compareTo",
        NOT = "not",
        INC = "inc",
        DEC = "dec",
        UNARY_PLUS = "unaryPlus",
        UNARY_MINUS = "unaryMinus",
        PLUS = "plus",
        MINUS = "minus",
        TIMES = "times",
        DIV = "div",
        REM = "rem",
        RANGE_TO = "rangeTo",
        RANGE_UNTIL = "rangeUntil",
        PLUS_ASSIGN = "plusAssign",
        MINUS_ASSIGN = "minusAssign",
        TIMES_ASSIGN = "timesAssign",
        DIV_ASSIGN = "divAssign",
        REM_ASSIGN = "remAssign",
        GET_VALUE = "getValue",
        SET_VALUE = "setValue",
        PROVIDE_DELEGATE = "provideDelegate",
        VALUES = "values",
        VALUE_OF = "valueOf",
        ENTRIES = "entries",
        COPY = "copy",
    }

}

// ------------------------------------------------------------------------------- builder

pub(crate) struct Builder<'t> {
    pub t: &'t SyntaxTree,
    /// The arena nodes are currently allocated in.
    pub arena: Body,
    pub key: ArenaKey,
    /// Outer arenas while building a body (the file arena first).
    saved: Vec<(ArenaKey, Body)>,
    pub bodies: Vec<Body>,
    pub ctx: Context,
    pub builtins: Builtins,
    pub settings: LanguageSettings,
}

impl<'t> Builder<'t> {
    fn new(t: &'t SyntaxTree, settings: LanguageSettings) -> Builder<'t> {
        Builder {
            t,
            arena: Body::default(),
            key: ArenaKey::File,
            saved: Vec::new(),
            bodies: Vec::new(),
            ctx: Context::new(),
            builtins: Builtins::new(),
            settings,
        }
    }

    // ----------------------------------------------------------------------- arenas

    /// Builds a non-local executable body in its own arena; nested bodies share the arena of the
    /// enclosing body.
    pub fn with_body(&mut self, f: impl FnOnce(&mut Self) -> ExprId) -> Code {
        let (root, body) = self.with_body_arena(f);
        Code { body, root }
    }

    /// Runs `f` in a body arena (the current one when already inside a body).
    pub fn with_body_arena<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> (R, BodyId) {
        if let ArenaKey::Body(id) = self.key {
            return (f(self), id);
        }
        let id = BodyId::new(self.bodies.len() as u32);
        self.bodies.push(Body::default());
        let outer = std::mem::take(&mut self.arena);
        self.saved.push((self.key, outer));
        self.key = ArenaKey::Body(id);
        let r = f(self);
        let (key, outer) = self.saved.pop().expect("arena stack");
        self.bodies[id.idx()] = std::mem::replace(&mut self.arena, outer);
        self.key = key;
        (r, id)
    }

    pub fn arena_ref(&self, key: ArenaKey) -> &Body {
        self.arena_of(key)
    }

    fn arena_of(&self, key: ArenaKey) -> &Body {
        if key == self.key {
            return &self.arena;
        }
        if let Some((_, a)) = self.saved.iter().rev().find(|(k, _)| *k == key) {
            return a;
        }
        match key {
            ArenaKey::Body(id) => &self.bodies[id.idx()],
            ArenaKey::File => unreachable!("the file arena is always current or saved"),
        }
    }

    pub fn loc(&self, id: DeclId) -> DeclLoc {
        DeclLoc { key: self.key, id }
    }

    pub fn type_loc(&self, id: TypeRefId) -> TypeRefLoc {
        TypeRefLoc { key: self.key, id }
    }

    /// Reference from the current arena to `loc`.
    pub fn decl_ref(&self, loc: DeclLoc) -> DeclRef {
        if loc.key == self.key {
            DeclRef::Local(loc.id)
        } else {
            DeclRef::File(loc.id)
        }
    }

    pub fn expr(&mut self, source: Source, kind: ExprKind) -> ExprId {
        let id = ExprId::new(self.arena.exprs.len() as u32);
        self.arena.exprs.push(Expr { source, kind, ty: None });
        id
    }

    pub fn reserve_expr(&mut self) -> ExprId {
        self.expr(Source::NONE, ExprKind::Stub)
    }

    pub fn e(&self, id: ExprId) -> &Expr {
        &self.arena.exprs[id.idx()]
    }

    pub fn e_mut(&mut self, id: ExprId) -> &mut Expr {
        &mut self.arena.exprs[id.idx()]
    }

    /// The annotations of expression `id` of the current arena.
    pub fn e_annotations(&self, id: ExprId) -> &[ExprId] {
        self.arena.expr_annotations(id)
    }

    /// Appends annotations to expression `id` of the current arena.
    pub fn add_e_annotations(&mut self, id: ExprId, annotations: impl IntoIterator<Item = ExprId>) {
        let mut annotations = annotations.into_iter().peekable();
        if annotations.peek().is_some() {
            self.arena.expr_annotations.entry(id).or_default().extend(annotations);
        }
    }

    /// Replaces the annotations of expression `id` of the current arena.
    pub fn set_e_annotations(&mut self, id: ExprId, annotations: impl IntoIterator<Item = ExprId>) {
        self.arena.expr_annotations.remove(&id);
        self.add_e_annotations(id, annotations);
    }

    pub fn decl(&mut self, decl: Decl) -> DeclId {
        let id = DeclId::new(self.arena.decls.len() as u32);
        self.arena.decls.push(decl);
        id
    }

    /// Reserves a declaration id (the declaration is filled with `set_decl`).
    pub fn reserve_decl(&mut self) -> DeclId {
        self.decl(Decl {
            source: Source::NONE,
            name: *names::NO_NAME_PROVIDED_,
            origin: DeclOrigin::Source,
            modifiers: Modifiers::default(),
            annotations: Vec::new().into(),
            kind: DeclKind::DanglingModifierList { context_parameters: Vec::new() },
        })
    }

    pub fn set_decl(&mut self, id: DeclId, decl: Decl) {
        self.arena.decls[id.idx()] = decl;
    }

    pub fn d(&self, id: DeclId) -> &Decl {
        &self.arena.decls[id.idx()]
    }

    pub fn d_mut(&mut self, id: DeclId) -> &mut Decl {
        &mut self.arena.decls[id.idx()]
    }

    pub fn type_ref(&mut self, source: Source, kind: TypeRefKind) -> TypeRefId {
        let id = TypeRefId::new(self.arena.type_refs.len() as u32);
        self.arena.type_refs.push(TypeRef { source, kind, annotations: Default::default(), ty: None });
        id
    }

    pub fn tr(&self, id: TypeRefId) -> &TypeRef {
        &self.arena.type_refs[id.idx()]
    }

    /// `FirImplicitTypeRefImplWithoutSource`.
    pub fn implicit_type(&mut self) -> TypeRefId {
        self.type_ref(Source::NONE, TypeRefKind::Implicit)
    }

    pub fn implicit_builtin(&mut self, class: ClassId) -> TypeRefId {
        self.type_ref(Source::NONE, TypeRefKind::ImplicitBuiltin(class))
    }

    pub fn implicit_unit_type(&mut self) -> TypeRefId {
        self.implicit_builtin(self.builtins.unit)
    }

    pub fn implicit_any_type(&mut self) -> TypeRefId {
        self.implicit_builtin(self.builtins.any)
    }

    /// `copyWithNewSourceKind(kind)`: a copy of the type reference in the current arena.
    ///
    /// Within the same arena the copy shares the child nodes; across arenas it is a deep copy
    /// (syntactic type references are converted again from the CST).
    pub fn copy_type_ref(&mut self, from: TypeRefLoc, kind: Option<Desugaring>) -> TypeRefId {
        let mut tr = self.arena_of(from.key).type_refs[from.id.idx()].clone();
        if from.key != self.key {
            tr = self.deep_copy_type_ref(from.key, tr);
        }
        if let Some(kind) = kind {
            if !tr.source.node.is_none() {
                tr.source = tr.source.with_kind(kind);
            }
        }
        let id = TypeRefId::new(self.arena.type_refs.len() as u32);
        self.arena.type_refs.push(tr);
        id
    }

    fn deep_copy_type_ref(&mut self, from_key: ArenaKey, tr: TypeRef) -> TypeRef {
        let kind = match tr.kind {
            TypeRefKind::Generated { class, args } => {
                let args = args
                    .into_iter()
                    .map(|a| self.copy_type_ref(TypeRefLoc { key: from_key, id: a }, None))
                    .collect();
                TypeRefKind::Generated { class, args }
            }
            TypeRefKind::TypeParameter(r) => {
                let loc = match r {
                    DeclRef::Local(id) => DeclLoc { key: from_key, id },
                    DeclRef::File(id) => DeclLoc { key: ArenaKey::File, id },
                };
                TypeRefKind::TypeParameter(self.decl_ref(loc))
            }
            k @ (TypeRefKind::Implicit | TypeRefKind::ImplicitBuiltin(_) | TypeRefKind::Resolved(_)) => k,
            other => {
                // Syntactic type reference: convert the CST node again.
                if tr.source.is_real() && !tr.source.node.is_none() {
                    let n = NodeId(tr.source.node.0);
                    if let Some(r) = <ktrs_syntax::ast::KtTypeReference as ktrs_syntax::ast::AstNode>::cast(self.t, n) {
                        let id = self.to_fir_type(r);
                        return self.arena.type_refs[id.idx()].clone();
                    }
                }
                match other {
                    TypeRefKind::Error { diagnostic, .. } => TypeRefKind::Error { diagnostic, partially_resolved: None },
                    _ => TypeRefKind::Error { diagnostic: Diagnostic::syntax("Conversion failed"), partially_resolved: None },
                }
            }
        };
        TypeRef { source: tr.source, kind, annotations: Default::default(), ty: None }
    }

    // ----------------------------------------------------------------------- sources

    #[inline]
    pub fn src(&self, n: NodeId) -> Source {
        Source::real(Src(n.0))
    }

    #[inline]
    pub fn fake(&self, n: NodeId, kind: Desugaring) -> Source {
        Source::fake(Src(n.0), kind)
    }

    #[inline]
    pub fn text(&self, n: NodeId) -> &'t str {
        self.t.node_text(n)
    }

    #[inline]
    pub fn kind(&self, n: NodeId) -> ktrs_syntax::SyntaxKind {
        self.t.kind(n)
    }

    pub fn error_expr(&mut self, source: Source, diagnostic: Diagnostic) -> ExprId {
        self.expr(source, ExprKind::Error { diagnostic, expression: None, non_expression: None })
    }

    // ----------------------------------------------------------------------- context helpers

    /// `withContainerSymbol` (only the stack depth matters here).
    pub fn with_container<R>(&mut self, is_local: bool, f: impl FnOnce(&mut Self) -> R) -> R {
        if !is_local {
            self.ctx.container_depth += 1;
        }
        let r = f(self);
        if !is_local {
            self.ctx.container_depth -= 1;
        }
        r
    }

    /// `isDirectlyInsideCompanionBlock`.
    pub fn is_directly_inside_companion_block(&self) -> bool {
        self.ctx.current_companion_block_owner.is_some_and(|d| d == self.ctx.container_depth)
    }

    /// `withForcedLocalContext`.
    pub fn with_forced_local_context<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let old_local = self.ctx.in_local_context;
        self.ctx.in_local_context = true;
        let old_before = self.ctx.class_name_before_local_context;
        if !old_local {
            self.ctx.class_name_before_local_context = self.ctx.class_name;
        }
        let old_class_name = self.ctx.class_name;
        self.ctx.class_name = FqName::ROOT;
        let r = f(self);
        self.ctx.class_name_before_local_context = old_before;
        self.ctx.in_local_context = old_local;
        self.ctx.class_name = old_class_name;
        r
    }

    /// `withChildClassName`.
    pub fn with_child_class_name<R>(&mut self, name: Name, is_expect: bool, force_local_context: bool, f: impl FnOnce(&mut Self) -> R) -> R {
        if force_local_context {
            self.with_forced_local_context(|b| b.with_child_class_name_regardless_local_context(name, is_expect, f))
        } else {
            self.with_child_class_name_regardless_local_context(name, is_expect, f)
        }
    }

    fn with_child_class_name_regardless_local_context<R>(&mut self, name: Name, is_expect: bool, f: impl FnOnce(&mut Self) -> R) -> R {
        let old_class_name = self.ctx.class_name;
        self.ctx.class_name = old_class_name.child(name);
        let previous_is_expect = self.ctx.container_is_expect;
        self.ctx.container_is_expect = previous_is_expect || is_expect;
        let dispatch_receivers = self.ctx.dispatch_receiver_types_stack.len();
        let r = f(self);
        self.ctx.dispatch_receiver_types_stack.truncate(dispatch_receivers);
        self.ctx.class_name = old_class_name;
        self.ctx.container_is_expect = previous_is_expect;
        r
    }

    /// `withCapturedTypeParameters`.
    pub fn with_captured_type_parameters<R>(&mut self, status: bool, params: &[DeclId], f: impl FnOnce(&mut Self) -> R) -> R {
        let locs = params.iter().map(|p| self.loc(*p)).collect();
        self.ctx.captured_type_parameters.push((status, locs));
        let r = f(self);
        self.ctx.captured_type_parameters.pop();
        r
    }

    /// `appendOuterTypeParameters`.
    pub fn append_outer_type_parameters(&self, ignore_last_level: bool) -> Vec<DeclRef> {
        let mut out = Vec::new();
        let captured = &self.ctx.captured_type_parameters;
        for index in (0..captured.len()).rev() {
            let (is_inner_or_local, list) = &captured[index];
            if index + 1 < captured.len() || !ignore_last_level {
                for p in list {
                    out.push(self.decl_ref(*p));
                }
            }
            if !is_inner_or_local {
                break;
            }
        }
        out
    }

    /// `withNewLabel`.
    pub fn with_new_label<R>(&mut self, label: Label, user_node: Option<NodeId>, f: impl FnOnce(&mut Self) -> R) -> R {
        self.ctx.fir_labels.push(label);
        self.ctx.fir_label_user_node = user_node;
        let r = f(self);
        self.ctx.fir_labels.pop();
        self.ctx.fir_label_user_node = None;
        r
    }

    /// `currentDispatchReceiverType()`.
    pub fn current_dispatch_receiver_type(&self) -> Option<ClassId> {
        self.ctx.dispatch_receiver_types_stack.last().copied()
    }


    pub fn current_class_id(&self) -> ClassId {
        self.ctx.current_class_id(self.builtins.local_package)
    }
}
