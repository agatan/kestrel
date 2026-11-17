// A `var` delegated to a read-only `Map` (only `MutableMap` has `setValue`); the value type also differs.
package rows

class Row(values: Map<String, Int>) {
    var label: String by values
    val count: Int by values
}
