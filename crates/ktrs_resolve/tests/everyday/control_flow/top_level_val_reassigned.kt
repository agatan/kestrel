// A top-level `val` is assigned from a function.
package tuning

val maxRetries = 3

fun configure(args: List<String>) {
    if ("--no-retry" in args) {
        maxRetries = 0
    }
}
