// Lines were reordered: the local is used above its declaration.
package pricing

fun gross(net: Long): Long {
    val tax = net * rate / 100
    val rate = 19
    return net + tax
}
