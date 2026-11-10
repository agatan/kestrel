// An `init` block cannot suspend.
package caches

class RemoteCache {
    private val entries = HashMap<String, String>()

    init {
        warmUp()
    }

    private suspend fun warmUp() {
        entries["ready"] = "true"
    }
}
