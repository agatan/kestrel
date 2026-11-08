//! detekt `performance` rule set (detekt-rules-performance). Rules requiring type resolution
//! (SpreadOperator, ArrayPrimitive, CouldBeSequence) are listed in ../TYPE_RESOLUTION_RULES.md.

use crate::rule::RuleProvider;

mod for_each_on_range;
mod unnecessary_init_on_array;
mod unnecessary_part_of_binary_expression;
mod unnecessary_temporary_instantiation;
mod unnecessary_type_casting;

// Rules requiring type resolution.
mod array_primitive;
mod spread_operator;

mod could_be_sequence;

pub fn providers() -> Vec<RuleProvider> {
    vec![
        could_be_sequence::provider(),

        for_each_on_range::provider(),
        unnecessary_init_on_array::provider(),
        unnecessary_temporary_instantiation::provider(),
        unnecessary_type_casting::provider(),
        unnecessary_part_of_binary_expression::provider(),
        spread_operator::provider(),
        array_primitive::provider(),
    ]
}
