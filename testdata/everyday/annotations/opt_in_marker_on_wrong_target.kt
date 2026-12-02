// An opt-in marker is applied where markers are not allowed, and declared for type usages.
package everyday.annotations

@RequiresOptIn
@Retention(AnnotationRetention.SOURCE)
@Target(AnnotationTarget.TYPE, AnnotationTarget.FUNCTION, AnnotationTarget.VALUE_PARAMETER, AnnotationTarget.PROPERTY_GETTER, AnnotationTarget.LOCAL_VARIABLE)
annotation class Unstable

class Report(@Unstable val title: String) {
    val size: Int
        @Unstable get() = title.length

    fun print(@Unstable copies: Int) {
        @Unstable val text = title.repeat(copies)
    }
}
