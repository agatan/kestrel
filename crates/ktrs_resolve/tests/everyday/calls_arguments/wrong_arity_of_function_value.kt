// The callback takes one argument and is invoked with two.
package downloads

class Download(private val onProgress: (Int) -> Unit) {
    fun advance(done: Int, total: Int) {
        onProgress(done, total)
    }
}
