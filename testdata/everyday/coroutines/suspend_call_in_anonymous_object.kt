// The method of the anonymous object is not a suspend function.
package jobs

suspend fun cleanUp() {}

suspend fun cleanupTask(): Runnable = object : Runnable {
    override fun run() {
        cleanUp()
    }
}
