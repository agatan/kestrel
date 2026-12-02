// Valid: a private constructor used by the companion and by `copy`-like members.
package ids

class UserId private constructor(val value: Long) {
    fun next(): UserId = UserId(value + 1)

    companion object {
        val first = UserId(1)

        fun of(value: Long): UserId {
            require(value > 0)
            return UserId(value)
        }
    }
}

fun admin(): UserId = UserId.of(1).next()
