// `IOException` is caught without being imported.
package downloads

import java.net.URL

fun download(url: String): String {
    try {
        return URL(url).readText()
    } catch (e: IOException) {
        return ""
    }
}
