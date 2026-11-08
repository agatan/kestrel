//! Rebuilds a metadata string table in the order kotlinc interns strings, so `d1`/`d2` are
//! byte-identical to kotlinc's output however the producer built the protobuf.
//!
//! The order follows FirElementSerializer.kt (classProto, functionProto, propertyProto,
//! constructorProto, valueParameterProto, typeParameterProto, typeProto, typeAliasProto) and
//! FirJvmSerializerExtension.kt / JvmSignatureSerializer from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: expressed as an in-place renumbering of a finished protobuf.
//!
//! Protobuf lists lose how functions, properties and enum entries interleave in source, so the
//! producer passes that declaration order as [`Slot`]s.

use super::proto::*;
use super::writer::MetadataWriter;

/// One declaration, by its index in the corresponding protobuf list, in declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Function(usize),
    Property(usize),
    EnumEntry(usize),
    TypeAlias(usize),
    NestedClass(usize),
}

/// Renumbers `class` (in place) and returns the string table kotlinc would have produced.
pub fn canonicalize_class(old: &MetadataWriter, class: &mut Class, order: &[Slot]) -> MetadataWriter {
    let mut r = Renumber { old, new: MetadataWriter::new() };
    r.s(&mut class.fq_name);
    for tp in &mut class.type_parameter {
        r.type_parameter(tp);
    }
    for t in &mut class.supertype {
        r.ty(t);
    }
    for c in &mut class.constructor {
        for v in &mut c.value_parameter {
            r.value_parameter(v);
        }
        if let Some(sig) = &mut c.jvm_constructor_signature {
            r.method_signature(sig);
        }
        r.annotations(&mut c.annotation);
    }
    let mut seen = Seen::default();
    for &slot in order {
        match slot {
            Slot::Function(i) => r.function(&mut class.function[i]),
            Slot::Property(i) => r.property(&mut class.property[i]),
            Slot::EnumEntry(i) => {
                let e = &mut class.enum_entry[i];
                r.opt(&mut e.name);
                r.annotations(&mut e.annotation);
            }
            Slot::TypeAlias(_) | Slot::NestedClass(_) => continue,
        }
        seen.mark(slot);
    }
    // Nested classifiers come after all callables (computeNestedClassifiersForClass).
    for &slot in order {
        match slot {
            Slot::TypeAlias(i) => r.type_alias(&mut class.type_alias[i]),
            Slot::NestedClass(i) => r.s(&mut class.nested_class_name[i]),
            _ => continue,
        }
        seen.mark(slot);
    }
    seen.check(class.function.len(), class.property.len(), class.enum_entry.len(), class.type_alias.len(), class.nested_class_name.len());
    for n in &mut class.sealed_subclass_fq_name {
        r.s(n);
    }
    r.opt(&mut class.companion_object_name);
    r.opt(&mut class.inline_class_underlying_property_name);
    if let Some(t) = &mut class.inline_class_underlying_type {
        r.ty(t);
    }
    for t in &mut class.context_receiver_type {
        r.ty(t);
    }
    r.opt(&mut class.jvm_class_module_name);
    r.annotations(&mut class.annotation);
    r.new
}

/// Renumbers a file facade or multifile part (in place); see [`canonicalize_class`].
pub fn canonicalize_package(old: &MetadataWriter, package: &mut Package, order: &[Slot]) -> MetadataWriter {
    let mut r = Renumber { old, new: MetadataWriter::new() };
    let mut seen = Seen::default();
    for &slot in order {
        match slot {
            Slot::Function(i) => r.function(&mut package.function[i]),
            Slot::Property(i) => r.property(&mut package.property[i]),
            Slot::TypeAlias(i) => r.type_alias(&mut package.type_alias[i]),
            Slot::EnumEntry(_) | Slot::NestedClass(_) => panic!("{slot:?} in a package part"),
        }
        seen.mark(slot);
    }
    seen.check(package.function.len(), package.property.len(), 0, package.type_alias.len(), 0);
    r.opt(&mut package.jvm_package_module_name);
    r.new
}

/// Guards against a producer forgetting to record a declaration (it would keep a stale index).
#[derive(Default)]
struct Seen(std::collections::HashSet<(u8, usize)>);
impl Seen {
    fn mark(&mut self, slot: Slot) {
        let key = match slot {
            Slot::Function(i) => (0, i),
            Slot::Property(i) => (1, i),
            Slot::EnumEntry(i) => (2, i),
            Slot::TypeAlias(i) => (3, i),
            Slot::NestedClass(i) => (4, i),
        };
        assert!(self.0.insert(key), "declaration slot {slot:?} recorded twice");
    }
    fn check(&self, functions: usize, properties: usize, entries: usize, aliases: usize, nested: usize) {
        for (kind, n) in [functions, properties, entries, aliases, nested].into_iter().enumerate() {
            for i in 0..n {
                assert!(self.0.contains(&(kind as u8, i)), "declaration order misses kind {kind} index {i}");
            }
        }
    }
}

struct Renumber<'a> {
    old: &'a MetadataWriter,
    new: MetadataWriter,
}

impl Renumber<'_> {
    fn s(&mut self, index: &mut i32) {
        *index = self.old.reintern(*index, &mut self.new);
    }
    fn opt(&mut self, index: &mut Option<i32>) {
        if let Some(i) = index {
            self.s(i);
        }
    }
    fn function(&mut self, f: &mut Function) {
        self.s(&mut f.name);
        if let Some(t) = &mut f.return_type {
            self.ty(t);
        }
        for tp in &mut f.type_parameter {
            self.type_parameter(tp);
        }
        for (t, v) in f.context_receiver_type.iter_mut().zip(&mut f.context_parameter) {
            self.ty(t);
            self.value_parameter(v);
        }
        if let Some(t) = &mut f.receiver_type {
            self.ty(t);
        }
        if let Some(t) = &mut f.companion_extension_receiver_type {
            self.ty(t);
        }
        for v in &mut f.value_parameter {
            self.value_parameter(v);
        }
        if let Some(sig) = &mut f.jvm_method_signature {
            self.method_signature(sig);
        }
        self.annotations(&mut f.annotation);
        self.annotations(&mut f.extension_receiver_annotation);
    }
    fn property(&mut self, p: &mut Property) {
        if let Some(v) = &mut p.setter_value_parameter {
            self.value_parameter(v);
        }
        self.s(&mut p.name);
        if let Some(t) = &mut p.return_type {
            self.ty(t);
        }
        for tp in &mut p.type_parameter {
            self.type_parameter(tp);
        }
        for (t, v) in p.context_receiver_type.iter_mut().zip(&mut p.context_parameter) {
            self.ty(t);
            self.value_parameter(v);
        }
        if let Some(t) = &mut p.receiver_type {
            self.ty(t);
        }
        if let Some(t) = &mut p.companion_extension_receiver_type {
            self.ty(t);
        }
        if let Some(sig) = &mut p.jvm_property_signature {
            // Method signatures are arguments of propertySignature(), so they are interned
            // before the field signature it builds.
            for m in [&mut sig.synthetic_method, &mut sig.delegate_method, &mut sig.getter, &mut sig.setter]
                .into_iter()
                .flatten()
            {
                self.method_signature(m);
            }
            if let Some(f) = &mut sig.field {
                self.opt(&mut f.name);
                self.opt(&mut f.desc);
            }
        }
        for list in [
            &mut p.getter_annotation,
            &mut p.setter_annotation,
            &mut p.annotation,
            &mut p.extension_receiver_annotation,
            &mut p.backing_field_annotation,
            &mut p.delegate_field_annotation,
        ] {
            self.annotations(list);
        }
    }
    fn type_alias(&mut self, a: &mut TypeAlias) {
        self.s(&mut a.name);
        for tp in &mut a.type_parameter {
            self.type_parameter(tp);
        }
        if let Some(t) = &mut a.underlying_type {
            self.ty(t);
        }
        if let Some(t) = &mut a.expanded_type {
            self.ty(t);
        }
        self.annotations(&mut a.annotation);
    }
    fn value_parameter(&mut self, v: &mut ValueParameter) {
        self.s(&mut v.name);
        if let Some(t) = &mut v.type_ {
            self.ty(t);
        }
        if let Some(t) = &mut v.vararg_element_type {
            self.ty(t);
        }
        if let Some(value) = &mut v.annotation_parameter_default_value {
            self.annotation_value(value);
        }
        self.annotations(&mut v.annotation);
    }
    fn type_parameter(&mut self, tp: &mut TypeParameter) {
        self.s(&mut tp.name);
        self.annotations(&mut tp.annotation);
        for t in &mut tp.upper_bound {
            self.ty(t);
        }
    }
    fn ty(&mut self, t: &mut Type) {
        self.opt(&mut t.class_name);
        self.opt(&mut t.type_alias_name);
        self.opt(&mut t.type_parameter_name);
        for a in &mut t.argument {
            if let Some(t) = &mut a.type_ {
                self.ty(t);
            }
        }
        if let Some(o) = &mut t.outer_type {
            self.ty(o);
        }
        self.annotations(&mut t.annotation);
        if let Some(u) = &mut t.flexible_upper_bound {
            self.ty(u);
        }
        self.opt(&mut t.flexible_type_capabilities_id);
        if let Some(a) = &mut t.abbreviated_type {
            self.ty(a);
        }
    }
    fn method_signature(&mut self, m: &mut JvmMethodSignature) {
        self.opt(&mut m.name);
        self.opt(&mut m.desc);
    }
    fn annotations(&mut self, list: &mut [Annotation]) {
        for a in list {
            self.annotation(a);
        }
    }
    fn annotation(&mut self, a: &mut Annotation) {
        self.s(&mut a.id);
        for arg in &mut a.argument {
            self.s(&mut arg.name_id);
            self.annotation_value(&mut arg.value);
        }
    }
    fn annotation_value(&mut self, v: &mut AnnotationValue) {
        self.opt(&mut v.string_value);
        self.opt(&mut v.class_id);
        self.opt(&mut v.enum_value_id);
        if let Some(a) = &mut v.annotation {
            self.annotation(a);
        }
        for e in &mut v.array_element {
            self.annotation_value(e);
        }
    }
}
