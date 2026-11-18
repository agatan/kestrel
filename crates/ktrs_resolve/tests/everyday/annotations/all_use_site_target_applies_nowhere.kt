// `@all:` with an annotation that fits no part of the property, and on things that are not properties.
package everyday.annotations

@Target(AnnotationTarget.CLASS)
annotation class OnClass

@Target(AnnotationTarget.FIELD)
annotation class OnField

class Account(@all:OnClass val owner: String, @all:OnField limit: Int) {
    @all:OnField
    val doubled: Int get() = 2

    @all:OnField
    val lazyName: String by lazy { owner }

    @all:OnField
    fun describe(): String = owner
}
