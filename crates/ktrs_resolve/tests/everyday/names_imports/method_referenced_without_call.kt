// The parentheses of `isEmpty()` are missing.
package validation.forms

class Form(val fields: Map<String, String>) {
    fun isBlank(): Boolean = fields.isEmpty || fields.values.all { it.isBlank() }
}
