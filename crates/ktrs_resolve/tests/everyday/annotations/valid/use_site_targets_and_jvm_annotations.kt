// Valid: use-site targets, @JvmStatic in a companion, @JvmField, @JvmOverloads, @Suppress.
package holders

@Target(AnnotationTarget.FIELD, AnnotationTarget.PROPERTY_GETTER, AnnotationTarget.VALUE_PARAMETER, AnnotationTarget.PROPERTY)
annotation class Inject

class Holder(@param:Inject val name: String, @field:Inject val id: Long) {
    @get:Inject
    val label: String get() = "$name#$id"

    @JvmField
    val version = 1

    @Inject
    var note: String = ""

    @JvmOverloads
    fun describe(prefix: String = "", suffix: String = ""): String = prefix + label + suffix

    companion object {
        @JvmStatic
        fun default(): Holder = Holder("default", 0)

        @JvmField
        val EMPTY = Holder("", -1)
    }
}

@Suppress("UNCHECKED_CAST")
fun <T> cast(value: Any): T = value as T
