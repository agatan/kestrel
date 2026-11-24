// Valid: protected static Java members can be imported from another package; they are used
// from a subclass.
package app

import geometry.Shape
import geometry.Shape.DEFAULT_SIDES
import geometry.Shape.describe

class Square : Shape() {
    fun text(): String = describe(DEFAULT_SIDES)
}
