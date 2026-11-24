//! Declaration-level Java syntax tree. Method bodies, initializer blocks and the bodies of enum
//! constants are skipped; expressions are kept only as far as constant evaluation and annotation
//! values need them ([`Expr::Other`] stands for everything else).

use ktrs_sema::name::Name;

use crate::model::{PrimitiveType, SourceSpan};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ident {
    pub name: Name,
    pub span: SourceSpan,
}

#[derive(Clone, Debug, Default)]
pub struct CompilationUnit {
    pub package: Option<PackageDecl>,
    pub imports: Vec<ImportDecl>,
    pub types: Vec<TypeDecl>,
    /// The module declaration of a `module-info.java`.
    pub module: Option<ModuleDecl>,
    pub errors: Vec<ParseError>,
}

/// A module declaration (JLS 7.7): its name, `requires` and `exports` directives (`opens`,
/// `uses` and `provides` are not modeled).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleDecl {
    /// Dotted name (`kotlin.stdlib`).
    pub name: String,
    pub is_open: bool,
    pub requires: Vec<ModuleRequires>,
    pub exports: Vec<ModuleExports>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleRequires {
    pub module: String,
    pub is_transitive: bool,
    pub is_static: bool,
}

/// `exports p;` (`to` empty) or `exports p to m1, m2;`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleExports {
    /// Dotted package name.
    pub package: String,
    pub to: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub offset: u32,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct PackageDecl {
    pub annotations: Vec<AnnotationAst>,
    pub name: Vec<Ident>,
}

#[derive(Clone, Debug)]
pub struct ImportDecl {
    pub kind: ImportKind,
    /// Without the trailing `.*`; for module imports, the module name.
    pub name: Vec<Ident>,
    pub on_demand: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportKind {
    Type,
    Static,
    Module,
}

pub mod modifier {
    pub const PUBLIC: u32 = 1 << 0;
    pub const PROTECTED: u32 = 1 << 1;
    pub const PRIVATE: u32 = 1 << 2;
    pub const STATIC: u32 = 1 << 3;
    pub const FINAL: u32 = 1 << 4;
    pub const ABSTRACT: u32 = 1 << 5;
    pub const NATIVE: u32 = 1 << 6;
    pub const SYNCHRONIZED: u32 = 1 << 7;
    pub const TRANSIENT: u32 = 1 << 8;
    pub const VOLATILE: u32 = 1 << 9;
    pub const STRICTFP: u32 = 1 << 10;
    pub const DEFAULT: u32 = 1 << 11;
    pub const SEALED: u32 = 1 << 12;
    pub const NON_SEALED: u32 = 1 << 13;
    pub const VALUE: u32 = 1 << 14;
}

#[derive(Clone, Debug, Default)]
pub struct Modifiers {
    pub flags: u32,
    pub annotations: Vec<AnnotationAst>,
    /// Preceded by a Javadoc comment with `@deprecated`.
    pub deprecated_doc: bool,
}

impl Modifiers {
    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeDeclKind {
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
}

#[derive(Clone, Debug)]
pub struct TypeDecl {
    pub kind: TypeDeclKind,
    pub modifiers: Modifiers,
    pub name: Ident,
    pub type_parameters: Vec<TypeParameterAst>,
    pub extends: Vec<TypeAst>,
    pub implements: Vec<TypeAst>,
    /// `None` without a `permits` clause.
    pub permits: Option<Vec<TypeAst>>,
    pub record_components: Vec<ParameterAst>,
    pub members: Vec<Member>,
    pub span: SourceSpan,
}

impl TypeDecl {
    pub fn is_interface(&self) -> bool {
        matches!(
            self.kind,
            TypeDeclKind::Interface | TypeDeclKind::Annotation
        )
    }

    pub fn nested_types(&self) -> impl Iterator<Item = &TypeDecl> {
        self.members.iter().filter_map(|m| match m {
            Member::Type(t) => Some(t),
            _ => None,
        })
    }

    pub fn nested_type(&self, name: Name) -> Option<&TypeDecl> {
        self.nested_types().find(|t| t.name.name == name)
    }
}

#[derive(Clone, Debug)]
pub enum Member {
    Field(FieldDecl),
    Method(MethodDecl),
    EnumConstant(EnumConstantDecl),
    Type(TypeDecl),
}

#[derive(Clone, Debug)]
pub struct FieldDecl {
    pub modifiers: Modifiers,
    /// The declarator's type (declarator dimensions already applied).
    pub ty: TypeAst,
    pub name: Ident,
    pub initializer: Option<Expr>,
    pub span: SourceSpan,
}

#[derive(Clone, Debug)]
pub struct EnumConstantDecl {
    pub modifiers: Modifiers,
    pub name: Ident,
    pub span: SourceSpan,
}

#[derive(Clone, Debug)]
pub struct MethodDecl {
    pub modifiers: Modifiers,
    pub type_parameters: Vec<TypeParameterAst>,
    /// `None` for constructors (including compact canonical constructors).
    pub return_type: Option<TypeAst>,
    pub name: Ident,
    pub parameters: Vec<ParameterAst>,
    /// Compact canonical record constructor: no parameter list.
    pub is_compact_constructor: bool,
    /// `default` value of an annotation interface element.
    pub default_value: Option<Expr>,
    pub has_body: bool,
    pub span: SourceSpan,
}

#[derive(Clone, Debug)]
pub struct ParameterAst {
    pub modifiers: Modifiers,
    /// For varargs, the array type (the `...` is its outermost level).
    pub ty: TypeAst,
    pub is_varargs: bool,
    pub name: Ident,
    pub span: SourceSpan,
}

#[derive(Clone, Debug)]
pub struct TypeParameterAst {
    pub annotations: Vec<AnnotationAst>,
    pub name: Ident,
    pub bounds: Vec<TypeAst>,
}

#[derive(Clone, Debug)]
pub enum TypeAst {
    Primitive {
        /// `None` is `void`.
        ty: Option<PrimitiveType>,
        annotations: Vec<AnnotationAst>,
        span: SourceSpan,
    },
    Class {
        /// Dot-separated parts as written (`java.util.Map.Entry` has four); annotations and type
        /// arguments are attached to the part they follow/precede.
        parts: Vec<TypePart>,
        span: SourceSpan,
    },
    Array {
        component: Box<TypeAst>,
        /// Annotations written before this level's `[` (or `...`).
        annotations: Vec<AnnotationAst>,
    },
    /// Only as a type argument.
    Wildcard {
        annotations: Vec<AnnotationAst>,
        /// `(is_extends, bound)`.
        bound: Option<(bool, Box<TypeAst>)>,
        span: SourceSpan,
    },
}

#[derive(Clone, Debug)]
pub struct TypePart {
    pub annotations: Vec<AnnotationAst>,
    pub name: Ident,
    /// `None` without `<...>`; `Some(vec![])` for a diamond (only in expressions).
    pub type_arguments: Option<Vec<TypeAst>>,
}

#[derive(Clone, Debug)]
pub struct AnnotationAst {
    pub name: Vec<Ident>,
    pub arguments: Vec<AnnotationArgumentAst>,
    pub span: SourceSpan,
}

#[derive(Clone, Debug)]
pub struct AnnotationArgumentAst {
    /// `None` for the single-element shorthand `@A(v)`.
    pub name: Option<Ident>,
    pub value: Expr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiteralKind {
    Int,
    Long,
    Float,
    Double,
    Char,
    String,
    TextBlock,
    True,
    False,
    Null,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Plus,
    Minus,
    BitNot,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Mul,
    Div,
    Rem,
    Add,
    Sub,
    Shl,
    Shr,
    UShr,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Ne,
    BitAnd,
    BitXor,
    BitOr,
    And,
    Or,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Literal {
        kind: LiteralKind,
        span: SourceSpan,
    },
    /// `a`, `a.b.c` (an expression name or a qualified constant reference).
    Name(Vec<Ident>),
    Unary(UnaryOp, Box<Expr>),
    /// A left-associative chain of operators of equal precedence: `first op1 e1 op2 e2 ...`.
    Binary {
        first: Box<Expr>,
        rest: Vec<(BinaryOp, Expr)>,
    },
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    Cast(TypeAst, Box<Expr>),
    Paren(Box<Expr>),
    /// `T.class` (also `int.class`, `void.class`, `T[].class`).
    ClassLiteral(TypeAst),
    /// `{a, b}` in annotation values and array initializers.
    ArrayInit(Vec<Expr>),
    Annotation(Box<AnnotationAst>),
    /// Any other expression (calls, `new`, lambdas, ...): never a constant.
    Other,
}
