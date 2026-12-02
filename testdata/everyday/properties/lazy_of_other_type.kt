// The lazy block yields a String for an Int property.
package tuning

class Tuning(private val env: Map<String, String>) {
    val threads: Int by lazy { env["THREADS"] ?: "4" }
}
