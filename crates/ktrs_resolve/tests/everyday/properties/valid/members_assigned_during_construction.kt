// Valid: `val` members assigned in several `init` blocks, with `this.`, in `when` branches and in constructors.
package tokens

enum class Kind { WORD, NUMBER }

class Token(raw: String) {
    val text: String
    val kind: Kind
    val length: Int
    var uses = 0
    private val normalized: String

    init {
        this.text = raw.trim()
    }

    val upper = text.uppercase()

    init {
        when {
            text.all { it.isDigit() } -> kind = Kind.NUMBER
            else -> kind = Kind.WORD
        }
        length = text.length
        normalized = upper.lowercase()
        uses = 1
        uses++
    }

    fun use(): String {
        uses += 1
        return normalized
    }
}

class Span {
    val start: Int
    val end: Int

    constructor(start: Int, end: Int) {
        this.start = start
        this.end = if (end < start) start else end
    }

    constructor(length: Int) : this(0, length)
}
