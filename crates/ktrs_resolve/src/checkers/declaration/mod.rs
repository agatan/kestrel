//! Declaration checkers.

pub mod annotation_class;
pub mod annotation_target;
pub mod anonymous_function_type_parameters;
pub mod class_variance;
pub mod conflicts;
pub mod const_property;
pub mod delegated_property;
pub mod exposed_visibility;
pub mod jvm_names;
pub mod lateinit;
pub mod modifier;
pub mod not_implemented;
pub mod operator_modifier;
pub mod overrides;
pub mod type_parameter_bounds;

pub mod unused_expression;

pub mod supertypes;

pub mod functions;
pub mod parameters;
pub mod class_kinds;
pub mod constructor_delegation;

pub mod annotation_declarations;
pub mod repeated_annotations;
pub mod property_accessors;
