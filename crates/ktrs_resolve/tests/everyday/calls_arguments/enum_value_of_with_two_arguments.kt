// `valueOf` takes only the name.
package levels

enum class Level { DEBUG, INFO, WARN, ERROR }

fun parse(text: String): Level = Level.valueOf(text, true)
