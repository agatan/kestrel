package vehicles

class Bike : Vehicle(2)

fun wheels(vehicle: Vehicle): String = when (vehicle) {
    is Car -> "four"
    is Bike -> "two"
}
