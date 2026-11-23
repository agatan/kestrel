// `operator fun equals` with a parameter type other than Any? does not override Any.equals.
class Money(val cents: Long) {
    operator fun equals(other: Money): Boolean = cents == other.cents
}
