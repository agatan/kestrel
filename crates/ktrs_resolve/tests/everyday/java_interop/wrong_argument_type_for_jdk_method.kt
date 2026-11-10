// `Thread.sleep` takes a number of milliseconds, not a String.
package waiting

fun pause(config: Map<String, String>) {
    Thread.sleep(config["pauseMillis"] ?: "100")
}
