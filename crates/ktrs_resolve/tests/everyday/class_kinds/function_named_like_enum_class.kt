// A top-level function has the name of an enum class and no parameters, like its constructor.
package everyday.classkinds

enum class Mode { FAST, SAFE }

fun Mode(): Mode = Mode.SAFE
