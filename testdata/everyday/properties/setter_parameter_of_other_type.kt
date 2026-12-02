// The setter parameter must have the type of the property.
package volume

class Speaker {
    var volume: Int = 5
        set(value: String) {
            field = value.toInt()
        }
}
