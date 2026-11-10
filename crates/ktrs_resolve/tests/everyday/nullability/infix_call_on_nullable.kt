// An infix function is called on a nullable receiver.
package paging

fun pages(offset: Int?, total: Int, size: Int): IntProgression = offset until total step size
