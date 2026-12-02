// The constructor is private; instances come from the factory function.
package ids

class UserId private constructor(val value: Long) {
    companion object {
        fun of(value: Long): UserId {
            require(value > 0)
            return UserId(value)
        }
    }
}

fun admin(): UserId = UserId(1)
