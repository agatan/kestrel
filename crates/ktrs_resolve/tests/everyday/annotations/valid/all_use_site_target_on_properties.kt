// `@all:` puts an annotation wherever it applies: parameter, property, field, getter, setter parameter.
package everyday.annotations

@Target(AnnotationTarget.VALUE_PARAMETER)
annotation class OnParameter

@Target(AnnotationTarget.FIELD)
annotation class OnField

@Target(AnnotationTarget.PROPERTY_GETTER, AnnotationTarget.PROPERTY_SETTER)
annotation class OnAccessors

@Target(AnnotationTarget.PROPERTY, AnnotationTarget.FIELD)
annotation class OnPropertyAndField

annotation class Everywhere

class Account(
    @all:OnParameter @all:OnField @all:OnAccessors @all:OnPropertyAndField @all:Everywhere val owner: String,
    @all:OnParameter var balance: Int,
) {
    @all:OnField
    @all:OnAccessors
    @all:Everywhere
    var limit: Int = 100

    @all:OnAccessors
    val doubled: Int get() = limit * 2
}
