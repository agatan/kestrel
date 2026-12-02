// A class tries to extend kotlin.Enum directly.
package levels

class Level(name: String, ordinal: Int) : Enum<Level>(name, ordinal)
