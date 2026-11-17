//! Declaration checkers.

pub mod annotation_class;
pub mod annotation_target;
pub mod anonymous_function_type_parameters;
pub mod class_variance;
pub mod conflicts;
pub mod const_property;
pub mod delegated_property;
pub mod exposed_visibility;
pub mod extension_shadowed;
pub mod inline_functions;
pub mod jvm_annotations;
pub mod jvm_names;
pub mod lateinit;
pub mod modifier;
pub mod not_implemented;
pub mod open_member;
pub mod published_api;
pub mod operator_modifier;
pub mod overrides;
pub mod property_accessors;
pub mod property_from_parameter;
pub mod property_initialization;
pub mod type_constraints;
pub mod type_parameter_bounds;

pub mod unused_expression;

pub mod constructor_delegation;
pub mod supertypes;

pub mod class_kinds;
pub mod value_class;
pub mod functions;
