//! Kotlin metadata protobuf serialization. Field numbers mirror `proto.rs` and upstream schemas.
use super::proto::*;
use crate::classfile::{Annotation as ClassAnnotation, ElementValue};

/// Minimal protobuf encoder; fields are written in schema order.
#[derive(Default, Clone, Debug)]
pub struct ProtoWriter {
    pub bytes: Vec<u8>,
}
impl ProtoWriter {
    pub fn varint(&mut self, mut v: u64) {
        while v >= 128 {
            self.bytes.push((v as u8) | 128);
            v >>= 7;
        }
        self.bytes.push(v as u8);
    }
    pub fn int(&mut self, field: u32, v: i64) {
        self.varint((field as u64) << 3);
        self.varint(v as u64);
    }
    pub fn sint(&mut self, field: u32, v: i64) {
        self.varint((field as u64) << 3);
        self.varint(((v << 1) ^ (v >> 63)) as u64);
    }
    pub fn data(&mut self, field: u32, bytes: &[u8]) {
        self.varint(((field as u64) << 3) | 2);
        self.varint(bytes.len() as u64);
        self.bytes.extend(bytes);
    }
    pub fn message(&mut self, field: u32, message: &impl EncodeMessage) {
        self.data(field, &message.to_bytes());
    }
    pub fn float(&mut self, field: u32, v: f32) {
        self.varint(((field as u64) << 3) | 5);
        self.bytes.extend(v.to_bits().to_le_bytes());
    }
    pub fn double(&mut self, field: u32, v: f64) {
        self.varint(((field as u64) << 3) | 1);
        self.bytes.extend(v.to_bits().to_le_bytes());
    }
    pub fn packed(&mut self, field: u32, values: &[i32]) {
        if !values.is_empty() {
            let mut p = Self::default();
            for v in values {
                p.varint(*v as i64 as u64);
            }
            self.data(field, &p.bytes);
        }
    }
}
pub trait EncodeMessage {
    fn encode(&self, w: &mut ProtoWriter);
    fn to_bytes(&self) -> Vec<u8> {
        let mut w = ProtoWriter::default();
        self.encode(&mut w);
        w.bytes
    }
}
impl<T: EncodeMessage> EncodeMessage for Box<T> {
    fn encode(&self, w: &mut ProtoWriter) {
        (**self).encode(w);
    }
}
impl EncodeMessage for StringTable {
    fn encode(&self, w: &mut ProtoWriter) {
        for v in &self.string {
            w.data(1, v.as_bytes());
        }
    }
}
impl EncodeMessage for QualifiedNameTable {
    fn encode(&self, w: &mut ProtoWriter) {
        for v in &self.qualified_name {
            w.message(1, v);
        }
    }
}
impl EncodeMessage for QualifiedName {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.parent_qualified_name {
            w.int(1, *v as i64);
        }
        w.int(2, self.short_name as i64);
        if let Some(v) = &self.kind {
            w.int(3, *v as i64);
        }
    }
}
impl EncodeMessage for Annotation {
    fn encode(&self, w: &mut ProtoWriter) {
        w.int(1, self.id as i64);
        for v in &self.argument {
            w.message(2, v);
        }
    }
}
impl EncodeMessage for AnnotationArgument {
    fn encode(&self, w: &mut ProtoWriter) {
        w.int(1, self.name_id as i64);
        w.message(2, &self.value);
    }
}
impl EncodeMessage for AnnotationValue {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.type_ {
            w.int(1, *v as i64);
        }
        if let Some(v) = &self.int_value {
            w.sint(2, *v as i64);
        }
        if let Some(v) = &self.float_value {
            w.float(3, *v);
        }
        if let Some(v) = &self.double_value {
            w.double(4, *v);
        }
        if let Some(v) = &self.string_value {
            w.int(5, *v as i64);
        }
        if let Some(v) = &self.class_id {
            w.int(6, *v as i64);
        }
        if let Some(v) = &self.enum_value_id {
            w.int(7, *v as i64);
        }
        if let Some(v) = &self.annotation {
            w.message(8, v);
        }
        for v in &self.array_element {
            w.message(9, v);
        }
        if let Some(v) = &self.flags {
            w.int(10, *v as i64);
        }
        if let Some(v) = &self.array_dimension_count {
            w.int(11, *v as i64);
        }
    }
}
impl EncodeMessage for Type {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.flags {
            w.int(1, *v as i64);
        }
        for v in &self.argument {
            w.message(2, v);
        }
        if let Some(v) = &self.nullable {
            w.int(3, *v as i64);
        }
        if let Some(v) = &self.flexible_type_capabilities_id {
            w.int(4, *v as i64);
        }
        if let Some(v) = &self.flexible_upper_bound {
            w.message(5, v);
        }
        if let Some(v) = &self.class_name {
            w.int(6, *v as i64);
        }
        if let Some(v) = &self.type_parameter {
            w.int(7, *v as i64);
        }
        if let Some(v) = &self.flexible_upper_bound_id {
            w.int(8, *v as i64);
        }
        if let Some(v) = &self.type_parameter_name {
            w.int(9, *v as i64);
        }
        if let Some(v) = &self.outer_type {
            w.message(10, v);
        }
        if let Some(v) = &self.outer_type_id {
            w.int(11, *v as i64);
        }
        if let Some(v) = &self.type_alias_name {
            w.int(12, *v as i64);
        }
        if let Some(v) = &self.abbreviated_type {
            w.message(13, v);
        }
        if let Some(v) = &self.abbreviated_type_id {
            w.int(14, *v as i64);
        }
        for v in &self.rich_error {
            w.message(15, v);
        }
        for v in &self.rich_error_id {
            w.int(16, *v as i64);
        }
        for v in &self.union_type_annotation {
            w.message(17, v);
        }
        for v in &self.annotation {
            w.message(100, v);
        }
        if let Some(v) = &self.jvm_is_raw {
            w.int(101, *v as i64);
        }
        for v in &self.builtins_type_annotation {
            w.message(150, v);
        }
    }
}
impl EncodeMessage for TypeArgument {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.projection {
            w.int(1, *v as i64);
        }
        if let Some(v) = &self.type_ {
            w.message(2, v);
        }
        if let Some(v) = &self.type_id {
            w.int(3, *v as i64);
        }
    }
}
impl EncodeMessage for TypeParameter {
    fn encode(&self, w: &mut ProtoWriter) {
        w.int(1, self.id as i64);
        w.int(2, self.name as i64);
        if let Some(v) = &self.reified {
            w.int(3, *v as i64);
        }
        if let Some(v) = &self.variance {
            w.int(4, *v as i64);
        }
        for v in &self.upper_bound {
            w.message(5, v);
        }
        w.packed(6, &self.upper_bound_id);
        for v in &self.annotation {
            w.message(100, v);
        }
        for v in &self.builtins_type_parameter_annotation {
            w.message(150, v);
        }
    }
}
impl EncodeMessage for Class {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.flags {
            w.int(1, *v as i64);
        }
        w.packed(2, &self.supertype_id);
        w.int(3, self.fq_name as i64);
        if let Some(v) = &self.companion_object_name {
            w.int(4, *v as i64);
        }
        for v in &self.type_parameter {
            w.message(5, v);
        }
        for v in &self.supertype {
            w.message(6, v);
        }
        w.packed(7, &self.nested_class_name);
        for v in &self.constructor {
            w.message(8, v);
        }
        for v in &self.function {
            w.message(9, v);
        }
        for v in &self.property {
            w.message(10, v);
        }
        for v in &self.type_alias {
            w.message(11, v);
        }
        for v in &self.enum_entry {
            w.message(13, v);
        }
        w.packed(16, &self.sealed_subclass_fq_name);
        if let Some(v) = &self.inline_class_underlying_property_name {
            w.int(17, *v as i64);
        }
        if let Some(v) = &self.inline_class_underlying_type {
            w.message(18, v);
        }
        if let Some(v) = &self.inline_class_underlying_type_id {
            w.int(19, *v as i64);
        }
        for v in &self.context_receiver_type {
            w.message(20, v);
        }
        w.packed(21, &self.context_receiver_type_id);
        for v in &self.annotation {
            w.message(25, v);
        }
        if let Some(v) = &self.type_table {
            w.message(30, v);
        }
        for v in &self.version_requirement {
            w.int(31, *v as i64);
        }
        if let Some(v) = &self.version_requirement_table {
            w.message(32, v);
        }
        for v in &self.compiler_plugin_data {
            w.message(33, v);
        }
        if let Some(v) = &self.jvm_class_module_name {
            w.int(101, *v as i64);
        }
        for v in &self.jvm_class_local_variable {
            w.message(102, v);
        }
        if let Some(v) = &self.jvm_anonymous_object_origin_name {
            w.int(103, *v as i64);
        }
        if let Some(v) = &self.jvm_class_flags {
            w.int(104, *v as i64);
        }
        for v in &self.builtins_class_annotation {
            w.message(150, v);
        }
    }
}
impl EncodeMessage for Package {
    fn encode(&self, w: &mut ProtoWriter) {
        for v in &self.function {
            w.message(3, v);
        }
        for v in &self.property {
            w.message(4, v);
        }
        for v in &self.type_alias {
            w.message(5, v);
        }
        if let Some(v) = &self.type_table {
            w.message(30, v);
        }
        if let Some(v) = &self.version_requirement_table {
            w.message(32, v);
        }
        if let Some(v) = &self.jvm_package_module_name {
            w.int(101, *v as i64);
        }
        for v in &self.jvm_package_local_variable {
            w.message(102, v);
        }
        if let Some(v) = &self.builtins_package_fq_name {
            w.int(151, *v as i64);
        }
    }
}
impl EncodeMessage for TypeTable {
    fn encode(&self, w: &mut ProtoWriter) {
        for v in &self.type_ {
            w.message(1, v);
        }
        if let Some(v) = &self.first_nullable {
            w.int(2, *v as i64);
        }
    }
}
impl EncodeMessage for Constructor {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.flags {
            w.int(1, *v as i64);
        }
        for v in &self.value_parameter {
            w.message(2, v);
        }
        for v in &self.annotation {
            w.message(3, v);
        }
        for v in &self.version_requirement {
            w.int(31, *v as i64);
        }
        for v in &self.compiler_plugin_data {
            w.message(32, v);
        }
        if let Some(v) = &self.jvm_constructor_signature {
            w.message(100, v);
        }
        for v in &self.builtins_constructor_annotation {
            w.message(150, v);
        }
    }
}
impl EncodeMessage for Function {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.old_flags {
            w.int(1, *v as i64);
        }
        w.int(2, self.name as i64);
        if let Some(v) = &self.return_type {
            w.message(3, v);
        }
        for v in &self.type_parameter {
            w.message(4, v);
        }
        if let Some(v) = &self.receiver_type {
            w.message(5, v);
        }
        for v in &self.value_parameter {
            w.message(6, v);
        }
        if let Some(v) = &self.return_type_id {
            w.int(7, *v as i64);
        }
        if let Some(v) = &self.receiver_type_id {
            w.int(8, *v as i64);
        }
        if let Some(v) = &self.flags {
            w.int(9, *v as i64);
        }
        for v in &self.context_receiver_type {
            w.message(10, v);
        }
        w.packed(11, &self.context_receiver_type_id);
        for v in &self.annotation {
            w.message(12, v);
        }
        for v in &self.context_parameter {
            w.message(13, v);
        }
        if let Some(v) = &self.companion_extension_receiver_type {
            w.message(14, v);
        }
        if let Some(v) = &self.companion_extension_receiver_type_id {
            w.int(15, *v as i64);
        }
        if let Some(v) = &self.type_table {
            w.message(30, v);
        }
        for v in &self.version_requirement {
            w.int(31, *v as i64);
        }
        if let Some(v) = &self.contract {
            w.message(32, v);
        }
        for v in &self.compiler_plugin_data {
            w.message(33, v);
        }
        for v in &self.extension_receiver_annotation {
            w.message(34, v);
        }
        if let Some(v) = &self.jvm_method_signature {
            w.message(100, v);
        }
        if let Some(v) = &self.jvm_lambda_class_origin_name {
            w.int(101, *v as i64);
        }
        for v in &self.builtins_function_annotation {
            w.message(150, v);
        }
    }
}
impl EncodeMessage for Property {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.old_flags {
            w.int(1, *v as i64);
        }
        w.int(2, self.name as i64);
        if let Some(v) = &self.return_type {
            w.message(3, v);
        }
        for v in &self.type_parameter {
            w.message(4, v);
        }
        if let Some(v) = &self.receiver_type {
            w.message(5, v);
        }
        if let Some(v) = &self.setter_value_parameter {
            w.message(6, v);
        }
        if let Some(v) = &self.getter_flags {
            w.int(7, *v as i64);
        }
        if let Some(v) = &self.setter_flags {
            w.int(8, *v as i64);
        }
        if let Some(v) = &self.return_type_id {
            w.int(9, *v as i64);
        }
        if let Some(v) = &self.receiver_type_id {
            w.int(10, *v as i64);
        }
        if let Some(v) = &self.flags {
            w.int(11, *v as i64);
        }
        for v in &self.context_receiver_type {
            w.message(12, v);
        }
        w.packed(13, &self.context_receiver_type_id);
        for v in &self.annotation {
            w.message(14, v);
        }
        for v in &self.getter_annotation {
            w.message(15, v);
        }
        for v in &self.setter_annotation {
            w.message(16, v);
        }
        for v in &self.context_parameter {
            w.message(17, v);
        }
        if let Some(v) = &self.companion_extension_receiver_type {
            w.message(18, v);
        }
        if let Some(v) = &self.companion_extension_receiver_type_id {
            w.int(19, *v as i64);
        }
        for v in &self.version_requirement {
            w.int(31, *v as i64);
        }
        for v in &self.compiler_plugin_data {
            w.message(32, v);
        }
        for v in &self.extension_receiver_annotation {
            w.message(33, v);
        }
        for v in &self.backing_field_annotation {
            w.message(34, v);
        }
        for v in &self.delegate_field_annotation {
            w.message(35, v);
        }
        if let Some(v) = &self.getter_contract {
            w.message(40, v);
        }
        if let Some(v) = &self.setter_contract {
            w.message(41, v);
        }
        if let Some(v) = &self.jvm_property_signature {
            w.message(100, v);
        }
        if let Some(v) = &self.jvm_flags {
            w.int(101, *v as i64);
        }
        for v in &self.builtins_property_annotation {
            w.message(150, v);
        }
        if let Some(v) = &self.builtins_compile_time_value {
            w.message(151, v);
        }
        for v in &self.builtins_property_getter_annotation {
            w.message(152, v);
        }
        for v in &self.builtins_property_setter_annotation {
            w.message(153, v);
        }
    }
}
impl EncodeMessage for ValueParameter {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.flags {
            w.int(1, *v as i64);
        }
        w.int(2, self.name as i64);
        if let Some(v) = &self.type_ {
            w.message(3, v);
        }
        if let Some(v) = &self.vararg_element_type {
            w.message(4, v);
        }
        if let Some(v) = &self.type_id {
            w.int(5, *v as i64);
        }
        if let Some(v) = &self.vararg_element_type_id {
            w.int(6, *v as i64);
        }
        for v in &self.annotation {
            w.message(7, v);
        }
        if let Some(v) = &self.annotation_parameter_default_value {
            w.message(8, v);
        }
        if let Some(v) = &self.equality_bound_type {
            w.message(9, v);
        }
        if let Some(v) = &self.equality_bound_type_id {
            w.int(10, *v as i64);
        }
        for v in &self.builtins_parameter_annotation {
            w.message(150, v);
        }
    }
}
impl EncodeMessage for TypeAlias {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.flags {
            w.int(1, *v as i64);
        }
        w.int(2, self.name as i64);
        for v in &self.type_parameter {
            w.message(3, v);
        }
        if let Some(v) = &self.underlying_type {
            w.message(4, v);
        }
        if let Some(v) = &self.underlying_type_id {
            w.int(5, *v as i64);
        }
        if let Some(v) = &self.expanded_type {
            w.message(6, v);
        }
        if let Some(v) = &self.expanded_type_id {
            w.int(7, *v as i64);
        }
        for v in &self.annotation {
            w.message(8, v);
        }
        for v in &self.version_requirement {
            w.int(31, *v as i64);
        }
        for v in &self.compiler_plugin_data {
            w.message(32, v);
        }
    }
}
impl EncodeMessage for EnumEntry {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.name {
            w.int(1, *v as i64);
        }
        for v in &self.annotation {
            w.message(2, v);
        }
        for v in &self.builtins_enum_entry_annotation {
            w.message(150, v);
        }
    }
}
impl EncodeMessage for VersionRequirement {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.version {
            w.int(1, *v as i64);
        }
        if let Some(v) = &self.version_full {
            w.int(2, *v as i64);
        }
        if let Some(v) = &self.level {
            w.int(3, *v as i64);
        }
        if let Some(v) = &self.error_code {
            w.int(4, *v as i64);
        }
        if let Some(v) = &self.message {
            w.int(5, *v as i64);
        }
        if let Some(v) = &self.version_kind {
            w.int(6, *v as i64);
        }
    }
}
impl EncodeMessage for VersionRequirementTable {
    fn encode(&self, w: &mut ProtoWriter) {
        for v in &self.requirement {
            w.message(1, v);
        }
    }
}
impl EncodeMessage for PackageFragment {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.strings {
            w.message(1, v);
        }
        if let Some(v) = &self.qualified_names {
            w.message(2, v);
        }
        if let Some(v) = &self.package {
            w.message(3, v);
        }
        for v in &self.class {
            w.message(4, v);
        }
        for v in &self.file_annotation {
            w.message(5, v);
        }
    }
}
impl EncodeMessage for Contract {
    fn encode(&self, w: &mut ProtoWriter) {
        for v in &self.effect {
            w.message(1, v);
        }
    }
}
impl EncodeMessage for Effect {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.effect_type {
            w.int(1, *v as i64);
        }
        for v in &self.effect_constructor_argument {
            w.message(2, v);
        }
        if let Some(v) = &self.conclusion_of_conditional_effect {
            w.message(3, v);
        }
        if let Some(v) = &self.kind {
            w.int(4, *v as i64);
        }
        if let Some(v) = &self.condition_kind {
            w.int(5, *v as i64);
        }
    }
}
impl EncodeMessage for Expression {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.flags {
            w.int(1, *v as i64);
        }
        if let Some(v) = &self.value_parameter_reference {
            w.int(2, *v as i64);
        }
        if let Some(v) = &self.constant_value {
            w.int(3, *v as i64);
        }
        if let Some(v) = &self.is_instance_type {
            w.message(4, v);
        }
        if let Some(v) = &self.is_instance_type_id {
            w.int(5, *v as i64);
        }
        for v in &self.and_argument {
            w.message(6, v);
        }
        for v in &self.or_argument {
            w.message(7, v);
        }
    }
}
impl EncodeMessage for CompilerPluginData {
    fn encode(&self, w: &mut ProtoWriter) {
        w.int(1, self.plugin_id as i64);
        w.data(2, &self.data);
    }
}
impl EncodeMessage for StringTableTypes {
    fn encode(&self, w: &mut ProtoWriter) {
        for v in &self.record {
            w.message(1, v);
        }
        w.packed(5, &self.local_name);
    }
}
impl EncodeMessage for StringTableRecord {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.range {
            w.int(1, *v as i64);
        }
        if let Some(v) = &self.predefined_index {
            w.int(2, *v as i64);
        }
        if let Some(v) = &self.operation {
            w.int(3, *v as i64);
        }
        w.packed(4, &self.substring_index);
        w.packed(5, &self.replace_char);
        if let Some(v) = &self.string {
            w.data(6, v.as_bytes());
        }
    }
}
impl EncodeMessage for JvmMethodSignature {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.name {
            w.int(1, *v as i64);
        }
        if let Some(v) = &self.desc {
            w.int(2, *v as i64);
        }
    }
}
impl EncodeMessage for JvmFieldSignature {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.name {
            w.int(1, *v as i64);
        }
        if let Some(v) = &self.desc {
            w.int(2, *v as i64);
        }
    }
}
impl EncodeMessage for JvmPropertySignature {
    fn encode(&self, w: &mut ProtoWriter) {
        if let Some(v) = &self.field {
            w.message(1, v);
        }
        if let Some(v) = &self.synthetic_method {
            w.message(2, v);
        }
        if let Some(v) = &self.getter {
            w.message(3, v);
        }
        if let Some(v) = &self.setter {
            w.message(4, v);
        }
        if let Some(v) = &self.delegate_method {
            w.message(5, v);
        }
    }
}

/// Constructs d1/d2 and the JVM `kotlin.Metadata` annotation for a class or package protobuf.
/// Mirrors `JvmStringTable`: predefined class names, descriptor operations and trivial ranges.
/// Indexes remain stable as declarations are added.
#[derive(Clone, Debug, Default)]
pub struct MetadataWriter {
    pub strings: Vec<String>,
    pub string_table: StringTableTypes,
    indices: std::collections::HashMap<String, i32>,
    /// What each index was interned as, so a table can be rebuilt in another order.
    entries: Vec<Entry>,
}
#[derive(Clone, Debug)]
enum Entry {
    String(String),
    Class(String),
    LocalClass(String),
}
impl MetadataWriter {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn string(&mut self, value: impl Into<String>) -> i32 {
        let value = value.into();
        if let Some(&i) = self.indices.get(&value) {
            return i;
        }
        let index = self.strings.len() as i32;
        self.indices.insert(value.clone(), index);
        self.entries.push(Entry::String(value.clone()));
        self.strings.push(value);
        if let Some(record) = self.string_table.record.last_mut().filter(|r| {
            r.predefined_index.is_none()
                && r.operation.is_none()
                && r.substring_index.is_empty()
                && r.replace_char.is_empty()
        }) {
            record.range = Some(record.range() + 1);
        } else {
            self.string_table.record.push(StringTableRecord::default());
        }
        index
    }
    /// A local or anonymous class name (`getQualifiedClassNameIndex(isLocal = true)`): a
    /// literal string, listed in `localName`.
    pub fn local_class_name(&mut self, value: impl Into<String>) -> i32 {
        let value = value.into();
        if let Some(&i) = self.indices.get(&value) {
            return i;
        }
        let index = self.strings.len() as i32;
        self.indices.insert(value.clone(), index);
        self.entries.push(Entry::LocalClass(value.clone()));
        self.strings.push(value);
        self.string_table.record.push(StringTableRecord::default());
        self.string_table.local_name.push(index);
        index
    }
    /// Class IDs use slash-separated packages and dot-separated nested class names.
    pub fn class_name(&mut self, value: impl Into<String>) -> i32 {
        let value = value.into();
        if let Some(&i) = self.indices.get(&value) {
            return i;
        }
        let index = self.strings.len() as i32;
        self.indices.insert(value.clone(), index);
        self.entries.push(Entry::Class(value.clone()));
        let mut record = StringTableRecord::default();
        if value.contains('$') {
            self.strings.push(value);
        } else if let Some(predefined) = super::name_resolver::PREDEFINED_STRINGS
            .iter()
            .position(|&s| s == value)
        {
            record.predefined_index = Some(predefined as i32);
            self.strings.push(String::new());
        } else {
            record.operation = Some(StringTableOperation::DescToClassId);
            self.strings.push(format!("L{};", value.replace('.', "$")));
        }
        self.string_table.record.push(record);
        index
    }
    /// The text interned at `index` (a string, or a class id for class names).
    pub fn strings_entry(&self, index: i32) -> String {
        match &self.entries[index as usize] {
            Entry::String(s) | Entry::Class(s) | Entry::LocalClass(s) => s.clone(),
        }
    }
    pub(crate) fn reintern(&self, index: i32, into: &mut MetadataWriter) -> i32 {
        match &self.entries[index as usize] {
            Entry::String(s) => into.string(s.as_str()),
            Entry::Class(c) => into.class_name(c.as_str()),
            Entry::LocalClass(c) => into.local_class_name(c.as_str()),
        }
    }
    pub fn annotation(&self, kind: i32, message: &impl EncodeMessage) -> ClassAnnotation<'static> {
        let table = self.string_table.to_bytes();
        let mut data = ProtoWriter::default();
        data.varint(table.len() as u64);
        data.bytes.extend(table);
        data.bytes.extend(message.to_bytes());
        let strings = |values: Vec<String>| {
            ElementValue::Array(
                values
                    .into_iter()
                    .map(|s| ElementValue::String(s.into()))
                    .collect(),
            )
        };
        ClassAnnotation {
            type_descriptor: "Lkotlin/Metadata;".into(),
            elements: vec![
                (
                    "mv".into(),
                    ElementValue::Array(vec![
                        ElementValue::Int(2),
                        ElementValue::Int(4),
                        ElementValue::Int(0),
                    ]),
                ),
                ("k".into(), ElementValue::Int(kind)),
                ("xi".into(), ElementValue::Int(48)),
                (
                    "d1".into(),
                    strings(super::bit_encoding::encode_bytes(&data.bytes)),
                ),
                ("d2".into(), strings(self.strings.clone())),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classfile::ClassFile;
    use crate::metadata::{KotlinClassHeader, KotlinMetadata, Message, NameResolver};
    #[test]
    fn kotlin_fixture_messages_roundtrip() {
        for bytes in [
            include_bytes!("../../tests/fixtures/kotlin/fx/kt/Point.class").as_slice(),
            include_bytes!("../../tests/fixtures/kotlin/fx/kt/ClassesKt.class").as_slice(),
            include_bytes!("../../tests/fixtures/kotlin/fx/kt/E.class").as_slice(),
            include_bytes!("../../tests/fixtures/kotlin/fx/kt/Expr.class").as_slice(),
        ] {
            let c = ClassFile::parse(bytes).unwrap();
            let h = KotlinClassHeader::read(&c).unwrap();
            match h.decode().unwrap() {
                KotlinMetadata::Class {
                    class,
                    name_resolver,
                } => {
                    assert_eq!(*class, Class::parse_from(&class.to_bytes()).unwrap());
                    assert_eq!(
                        name_resolver.types,
                        StringTableTypes::parse_from(&name_resolver.types.to_bytes()).unwrap()
                    );
                }
                KotlinMetadata::FileFacade { package, .. } => {
                    assert_eq!(*package, Package::parse_from(&package.to_bytes()).unwrap())
                }
                other => panic!("unexpected fixture {other:?}"),
            }
        }
    }
    #[test]
    fn generated_annotation_decodes() {
        let mut w = MetadataWriter::new();
        let name = w.class_name("test/Thing");
        let any = w.class_name("kotlin/Any");
        assert_eq!(any, w.class_name("kotlin/Any"));
        let c = Class {
            fq_name: name,
            supertype: vec![Type {
                class_name: Some(any),
                ..Default::default()
            }],
            ..Default::default()
        };
        let a = w.annotation(1, &c);
        let h =
            KotlinClassHeader::from_annotation(&a, &crate::metadata::MetadataVersion::instance())
                .unwrap();
        let KotlinMetadata::Class {
            class,
            name_resolver,
        } = h.decode().unwrap()
        else {
            panic!()
        };
        assert_eq!(*class, c);
        assert_eq!(
            name_resolver.qualified_class_name(name).unwrap(),
            "test/Thing"
        );
    }
    #[test]
    fn string_table_uses_kotlin_compression() {
        let mut w = MetadataWriter::new();
        assert_eq!(w.string("first"), 0);
        assert_eq!(w.string("second"), 1);
        assert_eq!(w.class_name("kotlin/String"), 2);
        assert_eq!(w.class_name("test/Outer.Inner"), 3);
        assert_eq!(w.class_name("test/Has$Dollar"), 4);
        assert_eq!(w.string("tail"), 5);
        assert_eq!(w.class_name("kotlin/String"), 2);
        assert_eq!(w.string_table.record.len(), 4);
        assert_eq!(w.string_table.record[0].range, Some(2));
        assert_eq!(w.string_table.record[1].predefined_index, Some(14));
        assert_eq!(
            w.string_table.record[2].operation,
            Some(StringTableOperation::DescToClassId)
        );
        assert_eq!(w.string_table.record[3].range, Some(2));
        assert_eq!(
            w.strings,
            [
                "first",
                "second",
                "",
                "Ltest/Outer$Inner;",
                "test/Has$Dollar",
                "tail"
            ]
        );
        let resolver = crate::metadata::JvmNameResolver::new(w.string_table, w.strings);
        assert_eq!(resolver.qualified_class_name(2).unwrap(), "kotlin/String");
        assert_eq!(
            resolver.qualified_class_name(3).unwrap(),
            "test/Outer.Inner"
        );
        assert_eq!(resolver.qualified_class_name(4).unwrap(), "test/Has$Dollar");
    }
    #[test]
    fn encoding_chunks_match_kotlin_boundary() {
        let encoded = super::super::bit_encoding::encode_bytes(&vec![1; 65532]);
        assert_eq!(encoded.len(), 1);
        assert_eq!(encoded[0].len(), 65533);
        let encoded = super::super::bit_encoding::encode_bytes(&vec![1; 65533]);
        assert_eq!(encoded.len(), 2);
        assert_eq!(encoded[1], "\u{1}");
    }
    #[test]
    fn bit_encoding_spans_modified_utf8_limits() {
        for n in [0, 1, 32766, 32767, 32768, 65535, 100000] {
            let bytes: Vec<_> = (0..n).map(|i| i as u8).collect();
            let encoded = super::super::bit_encoding::encode_bytes(&bytes);
            assert_eq!(
                super::super::bit_encoding::decode_bytes(&encoded).unwrap(),
                bytes
            );
            for s in encoded {
                assert!(
                    s.encode_utf16()
                        .map(|c| if c == 0 || c > 127 { 2 } else { 1 })
                        .sum::<usize>()
                        <= 65535
                );
            }
        }
    }
}
