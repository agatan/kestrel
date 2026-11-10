// The class is not Comparable and declares no `compareTo`.
package versions

class Version(val major: Int, val minor: Int)

fun isNewer(a: Version, b: Version): Boolean = a > b
