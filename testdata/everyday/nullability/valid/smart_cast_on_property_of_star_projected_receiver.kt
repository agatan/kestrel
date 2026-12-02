// Valid: a property of a star-projected receiver (`field.owner` with `field: Field<*>`) is smart cast by an `is` check, also through another property and in a `when` guard.
package catalog

open class Owner(val title: String)
class Shelf(title: String) : Owner(title) {
    val slots: List<String> = emptyList()
}

class Field<T>(val owner: Owner, val default: T)

class Form(val field: Field<*>) {
    fun slotCount(): Int = if (field.owner is Shelf) field.owner.slots.size else 0
}

fun slotsOf(form: Form): List<String> =
    if (form.field.owner is Shelf) form.field.owner.slots else emptyList()

fun describe(value: Any): String = when (value) {
    is Field<*> if value.owner is Shelf -> "shelf with ${value.owner.slots.size} slots"
    is Field<*> -> value.owner.title
    else -> "unknown"
}

fun firstSlot(fields: List<Field<*>>): String? {
    for (field in fields) {
        if (field.owner is Shelf) {
            return field.owner.slots.firstOrNull()
        }
    }
    return null
}
