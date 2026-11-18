// Valid: `@all:` puts an annotation on every element of a property it applies to; the property itself need not be one.
@Target(AnnotationTarget.VALUE_PARAMETER, AnnotationTarget.FIELD)
annotation class Column(val name: String)

@Target(AnnotationTarget.PROPERTY_GETTER, AnnotationTarget.PROPERTY_SETTER)
annotation class Traced

@Target(AnnotationTarget.FIELD)
annotation class Stored

class Account(
    @all:Column("owner") val owner: String,
    @all:Traced var balance: Long,
) {
    @all:Stored
    val opened: Long = 0

    @all:Traced
    var note: String = ""
}
