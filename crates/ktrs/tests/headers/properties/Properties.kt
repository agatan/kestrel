package headers.properties

const val ANSWER: Int = 42
const val TEXT: String = "header\u0000constant"
const val WIDE: Long = 1234567890123L
val top: String = "top"
var mutable: Int = 1
class Properties {
    lateinit var late: String
    var changed: String = "x"
        private set
    val delegated: String by lazy { "delegate" }
    var observed: Int by kotlin.properties.Delegates.observable(0) { _, _, _ -> }
    private val hidden: Int = 1
}
