// The arguments of annotations on accessors, the setter parameter and the backing field are
// checked like the property's own (`@get:`, `@set:`, `@setparam:`, `@field:`).
annotation class Column(val name: String)

var defaultName = "id"

class Row {
    @get:Column(defaultName)
    val id: Long = 0

    @field:Column(defaultName)
    val key: Long = 0

    var label: String = ""
        set(@Column(defaultName) value) { field = value }
}
