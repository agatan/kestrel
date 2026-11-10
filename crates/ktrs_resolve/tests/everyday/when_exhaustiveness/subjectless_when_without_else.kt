// A `when` without subject used as a value needs `else`.
package grades

fun grade(points: Int): String = when {
    points >= 90 -> "A"
    points >= 75 -> "B"
    points >= 60 -> "C"
}
