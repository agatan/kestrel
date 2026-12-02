// A list projected with `out` cannot accept elements.
package numbers

fun addDefault(values: MutableList<out Number>) {
    values.add(0)
}
