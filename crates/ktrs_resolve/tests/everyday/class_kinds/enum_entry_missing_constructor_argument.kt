// The enum got a second constructor parameter; one entry was not updated.
package planets

enum class Planet(val mass: Double, val radius: Double) {
    MERCURY(3.303e+23, 2.4397e6),
    VENUS(4.869e+24),
    EARTH(5.976e+24, 6.37814e6),
}
