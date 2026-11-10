// The class wraps a list but is not iterable itself.
package playlists

class Playlist(val name: String) {
    private val tracks = mutableListOf<String>()
    fun add(track: String) = tracks.add(track)
}

fun printAll(playlist: Playlist) {
    for (track in playlist) {
        println(track)
    }
}
