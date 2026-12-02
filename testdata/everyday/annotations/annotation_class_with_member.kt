// An annotation class cannot have a body with members.
package documentation

annotation class Doc(val text: String) {
    fun summary(): String = text.take(40)
}
