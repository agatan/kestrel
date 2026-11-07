//! Port of core/metadata/src/org/jetbrains/kotlin/metadata/deserialization/TypeTable.kt and
//! protoTypeTableUtil.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust; missing
//! types and bad ids are errors instead of exceptions.
//!
//! Every type position in the protos is either inline (`return_type`) or an index into the
//! enclosing `TypeTable` (`return_type_id`). These helpers return the inline type when present,
//! else the table entry, exactly like the Kotlin extension functions.

use super::proto;
use crate::error::{Error, Result};

/// A resolved type table: types at index `>= first_nullable` are marked nullable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeTable {
    pub types: Vec<proto::Type>,
}

impl TypeTable {
    pub fn new(table: Option<&proto::TypeTable>) -> TypeTable {
        let Some(table) = table else {
            return TypeTable::default();
        };
        let mut types = table.type_.clone();
        if let Some(first_nullable) = table.first_nullable {
            for (i, t) in types.iter_mut().enumerate() {
                if i as i64 >= first_nullable as i64 {
                    t.nullable = Some(true);
                }
            }
        }
        TypeTable { types }
    }

    pub fn get(&self, index: i32) -> Result<&proto::Type> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.types.get(i))
            .ok_or_else(|| {
                Error::MalformedMetadata(format!(
                    "type table index {index} out of range ({} types)",
                    self.types.len()
                ))
            })
    }

    fn pick<'a>(
        &'a self,
        inline: Option<&'a proto::Type>,
        id: Option<i32>,
    ) -> Result<Option<&'a proto::Type>> {
        match (inline, id) {
            (Some(t), _) => Ok(Some(t)),
            (None, Some(id)) => self.get(id).map(Some),
            (None, None) => Ok(None),
        }
    }

    fn required<'a>(
        &'a self,
        inline: Option<&'a proto::Type>,
        id: Option<i32>,
        what: &str,
    ) -> Result<&'a proto::Type> {
        self.pick(inline, id)?
            .ok_or_else(|| Error::MalformedMetadata(format!("No {what}")))
    }

    fn list<'a>(&'a self, inline: &'a [proto::Type], ids: &[i32]) -> Result<Vec<&'a proto::Type>> {
        if !inline.is_empty() {
            Ok(inline.iter().collect())
        } else {
            ids.iter().map(|&id| self.get(id)).collect()
        }
    }

    pub fn class_supertypes<'a>(&'a self, c: &'a proto::Class) -> Result<Vec<&'a proto::Type>> {
        self.list(&c.supertype, &c.supertype_id)
    }

    pub fn class_context_receiver_types<'a>(
        &'a self,
        c: &'a proto::Class,
    ) -> Result<Vec<&'a proto::Type>> {
        self.list(&c.context_receiver_type, &c.context_receiver_type_id)
    }

    pub fn inline_class_underlying_type<'a>(
        &'a self,
        c: &'a proto::Class,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(
            c.inline_class_underlying_type.as_ref(),
            c.inline_class_underlying_type_id,
        )
    }

    pub fn argument_type<'a>(
        &'a self,
        a: &'a proto::TypeArgument,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(a.type_.as_deref(), a.type_id)
    }

    pub fn flexible_upper_bound<'a>(
        &'a self,
        t: &'a proto::Type,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(t.flexible_upper_bound.as_deref(), t.flexible_upper_bound_id)
    }

    pub fn outer_type<'a>(&'a self, t: &'a proto::Type) -> Result<Option<&'a proto::Type>> {
        self.pick(t.outer_type.as_deref(), t.outer_type_id)
    }

    pub fn abbreviated_type<'a>(&'a self, t: &'a proto::Type) -> Result<Option<&'a proto::Type>> {
        self.pick(t.abbreviated_type.as_deref(), t.abbreviated_type_id)
    }

    pub fn rich_errors<'a>(&'a self, t: &'a proto::Type) -> Result<Vec<&'a proto::Type>> {
        self.list(&t.rich_error, &t.rich_error_id)
    }

    pub fn upper_bounds<'a>(&'a self, p: &'a proto::TypeParameter) -> Result<Vec<&'a proto::Type>> {
        self.list(&p.upper_bound, &p.upper_bound_id)
    }

    pub fn function_return_type<'a>(&'a self, f: &'a proto::Function) -> Result<&'a proto::Type> {
        self.required(
            f.return_type.as_ref(),
            f.return_type_id,
            "returnType in ProtoBuf.Function",
        )
    }

    pub fn function_receiver_type<'a>(
        &'a self,
        f: &'a proto::Function,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(f.receiver_type.as_ref(), f.receiver_type_id)
    }

    pub fn function_companion_extension_receiver_type<'a>(
        &'a self,
        f: &'a proto::Function,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(
            f.companion_extension_receiver_type.as_ref(),
            f.companion_extension_receiver_type_id,
        )
    }

    pub fn function_context_receiver_types<'a>(
        &'a self,
        f: &'a proto::Function,
    ) -> Result<Vec<&'a proto::Type>> {
        self.list(&f.context_receiver_type, &f.context_receiver_type_id)
    }

    /// `Expression.isInstanceType(typeTable)` (contracts).
    pub fn expression_is_instance_type<'a>(
        &'a self,
        e: &'a proto::Expression,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(e.is_instance_type.as_ref(), e.is_instance_type_id)
    }

    pub fn property_return_type<'a>(&'a self, p: &'a proto::Property) -> Result<&'a proto::Type> {
        self.required(
            p.return_type.as_ref(),
            p.return_type_id,
            "returnType in ProtoBuf.Property",
        )
    }

    pub fn property_receiver_type<'a>(
        &'a self,
        p: &'a proto::Property,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(p.receiver_type.as_ref(), p.receiver_type_id)
    }

    pub fn property_companion_extension_receiver_type<'a>(
        &'a self,
        p: &'a proto::Property,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(
            p.companion_extension_receiver_type.as_ref(),
            p.companion_extension_receiver_type_id,
        )
    }

    pub fn property_context_receiver_types<'a>(
        &'a self,
        p: &'a proto::Property,
    ) -> Result<Vec<&'a proto::Type>> {
        self.list(&p.context_receiver_type, &p.context_receiver_type_id)
    }

    pub fn value_parameter_type<'a>(
        &'a self,
        v: &'a proto::ValueParameter,
    ) -> Result<&'a proto::Type> {
        self.required(
            v.type_.as_ref(),
            v.type_id,
            "type in ProtoBuf.ValueParameter",
        )
    }

    pub fn vararg_element_type<'a>(
        &'a self,
        v: &'a proto::ValueParameter,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(v.vararg_element_type.as_ref(), v.vararg_element_type_id)
    }

    pub fn equality_bound_type<'a>(
        &'a self,
        v: &'a proto::ValueParameter,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(v.equality_bound_type.as_ref(), v.equality_bound_type_id)
    }

    pub fn type_alias_underlying_type<'a>(
        &'a self,
        a: &'a proto::TypeAlias,
    ) -> Result<&'a proto::Type> {
        self.required(
            a.underlying_type.as_ref(),
            a.underlying_type_id,
            "underlyingType in ProtoBuf.TypeAlias",
        )
    }

    pub fn type_alias_expanded_type<'a>(
        &'a self,
        a: &'a proto::TypeAlias,
    ) -> Result<&'a proto::Type> {
        self.required(
            a.expanded_type.as_ref(),
            a.expanded_type_id,
            "expandedType in ProtoBuf.TypeAlias",
        )
    }

    pub fn is_instance_type<'a>(
        &'a self,
        e: &'a proto::Expression,
    ) -> Result<Option<&'a proto::Type>> {
        self.pick(e.is_instance_type.as_ref(), e.is_instance_type_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_nullable_and_lookup() {
        let t = |c: i32| proto::Type {
            class_name: Some(c),
            ..Default::default()
        };
        let table = TypeTable::new(Some(&proto::TypeTable {
            type_: vec![t(0), t(1), t(2)],
            first_nullable: Some(1),
        }));
        assert!(!table.get(0).unwrap().nullable());
        assert!(table.get(1).unwrap().nullable());
        assert!(table.get(2).unwrap().nullable());
        assert!(table.get(3).is_err());
        let f = proto::Function {
            return_type_id: Some(2),
            ..Default::default()
        };
        assert_eq!(table.function_return_type(&f).unwrap().class_name, Some(2));
        let g = proto::Function::default();
        assert!(table.function_return_type(&g).is_err());
    }
}
