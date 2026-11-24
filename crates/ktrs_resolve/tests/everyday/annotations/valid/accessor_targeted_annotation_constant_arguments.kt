// Valid: the same annotations with constant arguments.
annotation class Column(val name: String)

const val DEFAULT_NAME = "id"

class Row {
    @get:Column(DEFAULT_NAME)
    val id: Long = 0

    @field:Column("key")
    val key: Long = 0

    @setparam:Column("label")
    var label: String = ""
}
