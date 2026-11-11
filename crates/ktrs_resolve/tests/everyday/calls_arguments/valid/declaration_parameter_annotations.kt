// Parameter and type annotations are outside the parameter default expression.
@Target(AnnotationTarget.TYPE, AnnotationTarget.VALUE_PARAMETER)
@Retention(AnnotationRetention.SOURCE)
annotation class Mark(val label: String)
const val label = "note"
fun read(@Mark(label) label: @Mark(label) String = ""): String = label
