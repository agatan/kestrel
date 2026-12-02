// A `val` of an object is assigned from outside.
package defaults

object Defaults {
    val timeoutSeconds = 30
    var retries = 3
}

fun relax() {
    Defaults.retries = 5
    Defaults.timeoutSeconds = 120
}
