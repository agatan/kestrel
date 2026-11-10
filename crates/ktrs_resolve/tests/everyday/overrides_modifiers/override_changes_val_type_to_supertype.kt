// The override widens the property type instead of narrowing it.
package animals

open class Animal(open val sound: String)

class Robot(override val sound: CharSequence) : Animal("beep")
