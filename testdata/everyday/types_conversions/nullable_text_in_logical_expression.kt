// A nullable String is used as an operand of `&&`, as in languages with truthy values.
package forms

class Field(val value: String?, val required: Boolean)

fun isFilled(field: Field): Boolean = field.required && field.value
