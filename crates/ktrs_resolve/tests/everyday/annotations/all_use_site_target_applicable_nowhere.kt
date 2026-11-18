// Mistake: the annotation applies to classes only, so `@all:` finds no element of the property to put it on.
@Target(AnnotationTarget.CLASS)
annotation class Entity

class Account {
    @all:Entity
    val opened: Long = 0
}
