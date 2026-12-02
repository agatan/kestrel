// Valid: getters, setters using `field`, private setters, getter-only properties without a type.
package profile

class Profile(private val first: String, private val last: String) {
    var nickname: String = ""
        set(value) {
            field = value.trim()
        }

    var visits: Int = 0
        private set

    val fullName: String
        get() = "$first $last"

    val initials get() = "${first.take(1)}${last.take(1)}"

    var loud: String
        get() = nickname.uppercase()
        set(value) {
            nickname = value.lowercase()
        }

    val size: Int = 0
        get() = field + nickname.length

    fun visit() {
        visits++
    }
}
