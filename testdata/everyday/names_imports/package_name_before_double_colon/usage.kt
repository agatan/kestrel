// A function reference is qualified with the package name: a package is not an expression.
package report

fun render(values: List<Int>): List<String> = values.map(report.format::plain)
