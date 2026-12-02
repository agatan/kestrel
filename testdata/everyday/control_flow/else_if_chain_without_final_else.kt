// The chain of `else if` has no final `else` but is used as the function result.
package grades

fun grade(points: Int): String =
    if (points >= 90) "A"
    else if (points >= 75) "B"
    else if (points >= 60) "C"
