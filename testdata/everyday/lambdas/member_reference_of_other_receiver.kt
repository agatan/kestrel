// `String::length` is passed where a function on Int is expected.
package lengths

fun lengths(codes: List<Int>): List<Int> = codes.map(String::length)
