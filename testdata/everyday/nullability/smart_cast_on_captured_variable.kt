// The callback runs later, when the local `var` may already have been reset.
package search

class Feed {
    private val listeners = mutableListOf<(String) -> Unit>()

    fun subscribe(listener: (String) -> Unit) {
        listeners.add(listener)
    }
}

fun countMatches(feed: Feed, initial: String?): () -> Int {
    var pattern = initial
    var matches = 0
    if (pattern != null) {
        feed.subscribe { if (it.contains(pattern)) matches++ }
    }
    pattern = null
    return { matches }
}
