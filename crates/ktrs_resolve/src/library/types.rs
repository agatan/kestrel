//! Port of compiler/fir/fir-deserialization/src/org/jetbrains/kotlin/fir/deserialization/
//! FirTypeDeserializer.kt (with `computeTypeAttributes` of compiler/fir/semantics.api/src/org/
//! jetbrains/kotlin/fir/CopyUtils.kt and `JavaAwareFlexibleTypeFactory` of
//! JvmClassFileBasedSymbolProvider.kt) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust;
//! classifiers are referenced by `ClassId` (lookup tags), so no symbol is loaded while types are
//! built.

use smallvec::SmallVec;

use ktrs_jvm::metadata::flags::TypeFlags;
use ktrs_jvm::metadata::proto::{self, Projection as ProtoProjection, Variance as ProtoVariance};
use ktrs_jvm::metadata::TypeTable;
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{AnnotationValue, ConstValue, TypeParamData};
use ktrs_sema::types::{
    attr_flags, Args, Attrs, ErrorKind, Projection, TypeData, TypeId, TypeKind, TypeParamId,
    Variance,
};

use super::annotations::AnnotationDeserializer;
use super::context::{fail, DResult, Names};
use super::extras;

/// `FirTypeDeserializer.FlexibleTypeFactory`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FlexibleTypeFactory {
    /// `FlexibleTypeFactory.Default` (built-ins).
    Default,
    /// `JvmClassFileBasedSymbolProvider.JavaAwareFlexibleTypeFactory`: `is_raw` makes a raw type.
    JavaAware,
}

enum Classifier {
    Class(ClassId),
    TypeParameter(TypeParamId),
}

/// `FirTypeDeserializer`.
pub(crate) struct TypeDeserializer<'a> {
    names: &'a Names<'a>,
    table: &'a TypeTable,
    annotations: &'a dyn AnnotationDeserializer,
    pub(crate) flexible: FlexibleTypeFactory,
    /// `typeParameterDescriptors` (proto id -> symbol), in declaration order.
    own: SmallVec<[(i32, TypeParamId); 2]>,
    /// `typeParameterNames` (own only).
    own_names: SmallVec<[(Name, TypeParamId); 2]>,
    parent: Option<&'a TypeDeserializer<'a>>,
}

fn convert_variance(v: ProtoVariance) -> Variance {
    match v {
        ProtoVariance::In => Variance::In,
        ProtoVariance::Out => Variance::Out,
        ProtoVariance::Inv => Variance::Invariant,
    }
}

fn kotlin(name: &str) -> ClassId {
    ClassId::top_level(FqName::ROOT.child(Name::new("kotlin")), Name::new(name))
}

/// `session.builtinTypes.nullableAnyType`.
pub(crate) fn nullable_any() -> TypeId {
    TypeId::class(kotlin("Any"), Args::new(), true)
}

impl<'a> TypeDeserializer<'a> {
    pub(crate) fn new(
        names: &'a Names<'a>,
        table: &'a TypeTable,
        annotations: &'a dyn AnnotationDeserializer,
        flexible: FlexibleTypeFactory,
        protos: &[proto::TypeParameter],
        parent: Option<&'a TypeDeserializer<'a>>,
    ) -> DResult<TypeDeserializer<'a>> {
        let mut d = TypeDeserializer {
            names,
            table,
            annotations,
            flexible,
            own: SmallVec::new(),
            own_names: SmallVec::new(),
            parent,
        };
        if protos.is_empty() {
            return Ok(d);
        }
        let mut allocated: SmallVec<[TypeParamId; 2]> = SmallVec::new();
        for p in protos {
            let name = names.name(p.name)?;
            let id = TypeParamId::alloc(TypeParamData {
                name,
                variance: convert_variance(p.variance()),
                is_reified: p.reified(),
                owner: Default::default(),
                bounds: Default::default(),
                annotations: Default::default(),
            });
            extras::set_type_parameter_annotations(
                id,
                annotations
                    .load_type_parameter_annotations(p, names)?
                    .into(),
            );
            // `typeParameterNames[name] = symbol` / `result[proto.id] = symbol`: a later
            // parameter with the same key replaces the earlier one in place.
            match d.own_names.iter_mut().find(|(n, _)| *n == name) {
                Some(slot) => slot.1 = id,
                None => d.own_names.push((name, id)),
            }
            match d.own.iter_mut().find(|(i, _)| *i == p.id) {
                Some(slot) => slot.1 = id,
                None => d.own.push((p.id, id)),
            }
            allocated.push(id);
        }
        for (p, id) in protos.iter().zip(allocated) {
            let mut bounds: Vec<TypeId> = Vec::new();
            for b in table.upper_bounds(p)? {
                bounds.push(d.type_(b)?);
            }
            // `addDefaultBoundIfNecessary`.
            if bounds.is_empty() {
                bounds.push(nullable_any());
            }
            id.data()
                .bounds
                .set(bounds.into())
                .expect("fresh type parameter");
        }
        Ok(d)
    }

    /// `ownTypeParameters`.
    pub(crate) fn own_type_parameters(&self) -> impl Iterator<Item = TypeParamId> + '_ {
        self.own.iter().map(|(_, t)| *t)
    }

    /// `computeClassifier`: local classes are replaced by `kotlin.Any`.
    fn compute_classifier(&self, index: i32) -> DResult<ClassId> {
        let id = self.names.class_id(index)?;
        Ok(if id.is_local() { kotlin("Any") } else { id })
    }

    /// `typeParameterSymbol`.
    fn type_parameter_symbol(&self, id: i32) -> Option<TypeParamId> {
        self.own
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, t)| *t)
            .or_else(|| self.parent?.type_parameter_symbol(id))
    }

    fn type_symbol(&self, p: &proto::Type) -> DResult<Option<Classifier>> {
        Ok(if let Some(c) = p.class_name {
            Some(Classifier::Class(self.compute_classifier(c)?))
        } else if let Some(c) = p.type_alias_name {
            Some(Classifier::Class(self.compute_classifier(c)?))
        } else if let Some(id) = p.type_parameter {
            self.type_parameter_symbol(id)
                .map(Classifier::TypeParameter)
        } else if let Some(n) = p.type_parameter_name {
            let name = Name::new(&self.names.string(n)?);
            self.own_names
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, t)| Classifier::TypeParameter(*t))
        } else {
            None
        })
    }

    /// `attributesFromAnnotations` = `loadTypeAnnotations(..).computeTypeAttributes(..)`.
    fn attributes_from_annotations(&self, p: &proto::Type) -> DResult<Attrs> {
        Ok(compute_type_attributes(
            &self.annotations.load_type_annotations(p, self.names)?,
        ))
    }

    /// `type(proto)` / `typeRef(proto).coneType`.
    pub(crate) fn type_(&self, p: &proto::Type) -> DResult<TypeId> {
        let attrs = self.attributes_from_annotations(p)?;
        self.type_with_attributes(p, attrs)
    }

    /// `rigidType(proto)`.
    pub(crate) fn rigid_type(&self, p: &proto::Type) -> DResult<TypeId> {
        let attrs = self.attributes_from_annotations(p)?;
        Ok(match self.rigid_type_with_attributes(p, &attrs)? {
            Some(t) => t,
            None => deserialization_error("?!id:0"),
        })
    }

    fn type_with_attributes(&self, p: &proto::Type, attrs: Attrs) -> DResult<TypeId> {
        if p.flexible_type_capabilities_id.is_some() {
            let lower = self.rigid_type_with_attributes(p, &attrs)?;
            let Some(upper_proto) = self.table.flexible_upper_bound(p)? else {
                return fail("flexible type without an upper bound");
            };
            let upper = self.rigid_type_with_attributes(upper_proto, &attrs)?;
            let is_dynamic = lower.and_then(|t| t.class_id()) == Some(kotlin("Nothing"))
                && upper.and_then(|t| t.class_id()) == Some(kotlin("Any"));
            if is_dynamic {
                // Both factories delegate to `Default.createDynamicType` = `ConeDynamicUnsupported`.
                return Ok(TypeId::error(ErrorKind::Other(
                    "Dynamic types are not supported on this platform".into(),
                )));
            }
            let (Some(lower), Some(upper)) = (lower, upper) else {
                return fail("flexible type with an unresolved bound");
            };
            return self.create_flexible_type(p, lower, upper);
        }
        Ok(match self.rigid_type_with_attributes(p, &attrs)? {
            Some(t) => t,
            None => deserialization_error("?!id:0"),
        })
    }

    fn create_flexible_type(
        &self,
        p: &proto::Type,
        lower: TypeId,
        upper: TypeId,
    ) -> DResult<TypeId> {
        if self.flexible == FlexibleTypeFactory::JavaAware && p.jvm_is_raw.is_some() {
            // `ConeRawType.create`: class-like bounds; the lower bound carries the RAW attribute.
            if !matches!(lower.kind(), TypeKind::Class { .. })
                || !matches!(upper.kind(), TypeKind::Class { .. })
            {
                return fail(format!("Raw bounds are expected to be class-like types, but {lower:?} and {upper:?} were found"));
            }
            let mut attrs = lower.attrs().clone();
            attrs.flags |= attr_flags::RAW;
            return Ok(TypeId::flexible(lower.with_attrs(attrs), upper));
        }
        Ok(TypeId::flexible(lower, upper))
    }

    fn collect_all_arguments<'p>(
        &'p self,
        p: &'p proto::Type,
        out: &mut Vec<&'p proto::TypeArgument>,
    ) -> DResult<()> {
        out.extend(p.argument.iter());
        if let Some(outer) = self.table.outer_type(p)? {
            self.collect_all_arguments(outer, out)?;
        }
        Ok(())
    }

    fn rigid_type_with_attributes(
        &self,
        p: &proto::Type,
        attrs: &Attrs,
    ) -> DResult<Option<TypeId>> {
        let Some(constructor) = self.type_symbol(p)? else {
            return Ok(None);
        };
        let class_id = match constructor {
            Classifier::TypeParameter(param) => {
                let t = TypeId::intern(TypeData {
                    kind: TypeKind::TypeParameter {
                        param,
                        nullable: p.nullable(),
                    },
                    attrs: attrs.clone(),
                });
                let t = if TypeFlags(p.flags()).is_definitely_not_null() {
                    // `ConeDefinitelyNotNullType.create(.., avoidComprehensiveCheck = true)`.
                    let not_null = TypeId::intern(TypeData {
                        kind: TypeKind::TypeParameter {
                            param,
                            nullable: false,
                        },
                        attrs: attrs.clone(),
                    });
                    TypeId::definitely_not_null(not_null)
                } else {
                    t
                };
                return Ok(Some(self.to_union_if_necessary(p, t)?));
            }
            Classifier::Class(c) => c,
        };
        let mut argument_protos = Vec::new();
        self.collect_all_arguments(p, &mut argument_protos)?;
        let mut arguments = Args::new();
        for a in argument_protos {
            arguments.push(self.type_argument(a)?);
        }
        // `extractSingleExtensionKindForDeserializedConeType` only finds kinds registered by
        // compiler plugins (none here).
        let class_like = if TypeFlags(p.flags()).is_suspend() {
            create_suspend_function_type(class_id, arguments, p.nullable(), attrs.clone())
        } else {
            TypeId::class_with_attrs(class_id, arguments, p.nullable(), attrs.clone())
        };
        let with_abbreviation = match self.table.abbreviated_type(p)? {
            Some(abbreviated) => match self.rigid_type_with_attributes(abbreviated, attrs)? {
                Some(a) => {
                    let mut new_attrs = class_like.attrs().clone();
                    new_attrs.abbreviation = Some(a);
                    class_like.with_attrs(new_attrs)
                }
                None => class_like,
            },
            None => class_like,
        };
        Ok(Some(self.to_union_if_necessary(p, with_abbreviation)?))
    }

    /// `toUnionIfNecessary`: rich-error union types have no representation yet; they become an
    /// error type instead of silently dropping the error component.
    fn to_union_if_necessary(&self, p: &proto::Type, t: TypeId) -> DResult<TypeId> {
        if self.table.rich_errors(p)?.is_empty() {
            Ok(t)
        } else {
            Ok(TypeId::error_with(
                ErrorKind::Other("union (rich error) types are not supported".into()),
                Some(t),
                None,
            ))
        }
    }

    /// `typeArgument`.
    fn type_argument(&self, a: &proto::TypeArgument) -> DResult<Projection> {
        let variance = match a.projection() {
            ProtoProjection::Star => return Ok(Projection::Star),
            ProtoProjection::In => Variance::In,
            ProtoProjection::Out => Variance::Out,
            ProtoProjection::Inv => Variance::Invariant,
        };
        let t = match self.table.argument_type(a)? {
            Some(t) => self.type_(t)?,
            None => deserialization_error("No type recorded"),
        };
        Ok(match variance {
            Variance::In => Projection::In(t),
            Variance::Out => Projection::Out(t),
            Variance::Invariant => Projection::Invariant(t),
        })
    }
}

fn deserialization_error(message: &str) -> TypeId {
    TypeId::error(ErrorKind::Other(message.into()))
}

/// Number of type parameters of a built-in function class (`toSymbol(session).typeParameters`),
/// for the classes a suspend function type can be serialized with.
fn function_class_type_parameter_count(class_id: ClassId) -> Option<usize> {
    let package = class_id.package().as_string();
    let name = class_id.relative().as_string();
    let prefix = match package.as_str() {
        "kotlin" => "Function",
        "kotlin.coroutines" => "SuspendFunction",
        "kotlin.reflect" if name.starts_with("KSuspendFunction") => "KSuspendFunction",
        "kotlin.reflect" => "KFunction",
        _ => return None,
    };
    let arity = name.strip_prefix(prefix)?;
    if arity.is_empty() || (arity.len() > 1 && arity.starts_with('0')) {
        return None;
    }
    arity.parse::<usize>().ok().map(|n| n + 1)
}

fn suspend_function(arity: usize) -> ClassId {
    ClassId::top_level(
        FqName::parse("kotlin.coroutines"),
        Name::new(&format!("SuspendFunction{arity}")),
    )
}

/// `createSuspendFunctionType`.
fn create_suspend_function_type(
    constructor: ClassId,
    arguments: Args,
    nullable: bool,
    attrs: Attrs,
) -> TypeId {
    let result = match function_class_type_parameter_count(constructor)
        .map(|n| n as isize - arguments.len() as isize)
    {
        Some(0) => {
            create_suspend_function_type_for_basic_case(constructor, arguments, nullable, attrs)
        }
        Some(1) if !arguments.is_empty() => {
            let arity = arguments.len() - 1;
            Some(TypeId::class_with_attrs(
                suspend_function(arity),
                arguments,
                nullable,
                attrs,
            ))
        }
        _ => None,
    };
    result.unwrap_or_else(|| {
        TypeId::error(ErrorKind::Other(
            format!("Bad suspend function in metadata with constructor: {constructor:?}").into(),
        ))
    })
}

/// `createSuspendFunctionTypeForBasicCase`.
fn create_suspend_function_type_for_basic_case(
    constructor: ClassId,
    arguments: Args,
    nullable: bool,
    attrs: Attrs,
) -> Option<TypeId> {
    let continuation = arguments
        .len()
        .checked_sub(2)
        .and_then(|i| arguments.get(i))?
        .type_or_none()?
        .lower_bound_if_flexible();
    let TypeKind::Class {
        class,
        args: continuation_args,
        ..
    } = continuation.kind()
    else {
        return None;
    };
    let is_continuation = continuation_args.len() == 1
        && *class
            == ClassId::top_level(
                FqName::parse("kotlin.coroutines"),
                Name::new("Continuation"),
            );
    if !is_continuation {
        return Some(TypeId::class_with_attrs(
            constructor,
            arguments,
            nullable,
            attrs,
        ));
    }
    let suspend_return_type = continuation_args[0];
    let value_parameters = &arguments[..arguments.len() - 2];
    let mut new_arguments: Args = value_parameters.iter().copied().collect();
    new_arguments.push(suspend_return_type);
    Some(TypeId::class_with_attrs(
        suspend_function(value_parameters.len()),
        new_arguments,
        nullable,
        attrs,
    ))
}

/// `List<FirAnnotation>.computeTypeAttributes(session, shouldExpandTypeAliases = false)`.
pub(crate) fn compute_type_attributes(annotations: &[AnnotationValue]) -> Attrs {
    let mut attrs = Attrs::default();
    for a in annotations {
        let id = a.class_id.as_string();
        match id.as_str() {
            "kotlin/internal/Exact" => attrs.flags |= attr_flags::EXACT,
            "kotlin/internal/NoInfer" => attrs.flags |= attr_flags::NO_INFER,
            "kotlin/ExtensionFunctionType" => attrs.flags |= attr_flags::EXTENSION_FUNCTION_TYPE,
            "kotlin/ContextFunctionTypeParams" => {
                let count = a
                    .arguments
                    .iter()
                    .find(|(n, _)| n.as_str() == "count")
                    .and_then(|(_, v)| match v {
                        ConstValue::Int(i) => Some(*i),
                        _ => None,
                    });
                attrs.context_function_type_params =
                    count.unwrap_or(0).clamp(0, u8::MAX as i32) as u8;
            }
            // The parameter name itself is not representable in `Attrs` yet.
            "kotlin/ParameterName" => attrs.flags |= attr_flags::PARAMETER_NAME,
            "kotlin/UnsafeVariance" => attrs.flags |= attr_flags::UNSAFE_VARIANCE,
            "kotlin/jvm/internal/EnhancedNullability" => {
                attrs.flags |= attr_flags::ENHANCED_NULLABILITY
            }
            _ => attrs.annotations.push(a.class_id),
        }
    }
    attrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn function_class_arity() {
        assert_eq!(
            function_class_type_parameter_count(ClassId::from_string("kotlin/Function2")),
            Some(3)
        );
        assert_eq!(
            function_class_type_parameter_count(ClassId::from_string(
                "kotlin/coroutines/SuspendFunction0"
            )),
            Some(1)
        );
        assert_eq!(
            function_class_type_parameter_count(ClassId::from_string(
                "kotlin/reflect/KSuspendFunction1"
            )),
            Some(2)
        );
        assert_eq!(
            function_class_type_parameter_count(ClassId::from_string("kotlin/Function")),
            None
        );
        assert_eq!(
            function_class_type_parameter_count(ClassId::from_string("kotlin/Function01")),
            None
        );
    }
}
