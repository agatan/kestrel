// `void` is `Unit` in Kotlin.
package closing

class Resource {
    fun close(): void {
        println("closed")
    }
}
