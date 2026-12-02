// The annotation allows functions only, the use-site targets ask for a field and a getter.
package everyday.annotations

@Target(AnnotationTarget.FUNCTION)
annotation class Traced

class Job(@param:Traced val name: String) {
    @field:Traced
    var attempts: Int = 0

    @get:Traced
    val finished: Boolean get() = attempts > 3

    @receiver:Traced
    fun retry() {
        attempts++
    }
}
