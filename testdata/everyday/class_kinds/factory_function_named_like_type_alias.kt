// A factory function has the name and parameters of a constructor seen through a type alias.
package everyday.classkinds

class Celsius(val degrees: Int)

typealias Temperature = Celsius

fun Temperature(degrees: Int): Celsius = Celsius(degrees + 1)
