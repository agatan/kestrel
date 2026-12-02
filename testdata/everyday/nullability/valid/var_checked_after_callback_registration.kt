// Valid for kotlinc 2.4.21: the local `var` is written by a callback, checked and used afterwards.
package search

class Feed {
    private val listeners = mutableListOf<(String) -> Unit>()

    fun subscribe(listener: (String) -> Unit) {
        listeners.add(listener)
    }
}

fun latestLength(feed: Feed): Int {
    var latest: String? = null
    feed.subscribe { latest = it }
    if (latest != null) {
        return latest.length
    }
    return 0
}
