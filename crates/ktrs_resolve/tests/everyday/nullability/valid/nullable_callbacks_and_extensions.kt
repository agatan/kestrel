// Valid: `?.invoke`, extensions declared on nullable receivers, toString() on null.
package uploads

class Upload(private val onDone: ((Long) -> Unit)?) {
    fun finish(bytes: Long) {
        onDone?.invoke(bytes)
        if (onDone != null) onDone(bytes)
    }
}

fun String?.orDash(): String = this ?: "-"

fun render(name: String?, size: Long?): String = name.orDash() + " " + size.toString() + " " + name.isNullOrBlank()
