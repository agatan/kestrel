// A nullable callback is invoked like a function.
package uploads

class Upload(private val onDone: ((Long) -> Unit)?) {
    fun finish(bytes: Long) {
        onDone(bytes)
    }
}
