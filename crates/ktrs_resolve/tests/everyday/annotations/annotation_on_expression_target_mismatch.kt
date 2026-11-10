// The annotation is declared for properties and applied to a parameter.
package validation

@Target(AnnotationTarget.PROPERTY)
annotation class NotBlank

fun register(@NotBlank name: String): String = name.trim()
