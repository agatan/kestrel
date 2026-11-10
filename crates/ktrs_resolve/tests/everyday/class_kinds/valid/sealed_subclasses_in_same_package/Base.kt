// Valid: subclasses of a sealed class in other files of the same package.
package vehicles

sealed class Vehicle(val wheels: Int)

class Car : Vehicle(4)
