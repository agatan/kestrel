// An infix function takes exactly one parameter.
package ranges

class Version(val major: Int, val minor: Int) {
    infix fun between(low: Version, high: Version): Boolean = major in low.major..high.major
}
