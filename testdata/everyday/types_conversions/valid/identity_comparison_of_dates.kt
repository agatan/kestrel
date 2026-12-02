// `===` on java.time.LocalDate compiles, but LocalDate is value-based: kotlinc warns about the identity comparison.
package calendar

import java.time.LocalDate

class Booking(val from: LocalDate, val to: LocalDate)

fun isSingleDay(b: Booking): Boolean = b.from === b.to

fun sameStart(a: Booking, b: Booking): Boolean = a.from == b.from
