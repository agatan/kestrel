// `Triangle` was added in another file of the package; the `when` here was not extended.
package shapes

fun area(shape: Shape): Double = when (shape) {
    is Circle -> 3.14159 * shape.radius * shape.radius
    is Square -> shape.side * shape.side
}
