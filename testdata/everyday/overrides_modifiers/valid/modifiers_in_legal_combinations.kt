// Valid: combinations of modifiers that are allowed.
package templates

abstract class Template {
    protected abstract fun body(): String
    internal open fun title(): String = "untitled"
    private val cache = HashMap<String, String>()

    fun render(): String = cache.getOrPut(title()) { "<html>${body()}</html>" }

    protected open inner class Section
    private companion object
}

class Version(val major: Int) {
    infix fun newerThan(other: Version): Boolean = major > other.major
    operator fun plus(steps: Int): Version = Version(major + steps)
    tailrec fun gcd(a: Int, b: Int): Int = if (b == 0) a else gcd(b, a % b)
}

internal inline fun <reified T> typeName(): String = T::class.java.name

private const val LIMIT = 3

val newer = Version(2) newerThan Version(1) + LIMIT
