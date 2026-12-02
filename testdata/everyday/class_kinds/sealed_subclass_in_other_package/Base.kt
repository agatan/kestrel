package vehicles

sealed class Vehicle(val wheels: Int)

class Car : Vehicle(4)
