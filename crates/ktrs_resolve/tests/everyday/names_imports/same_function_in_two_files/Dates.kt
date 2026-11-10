// The same top-level helper exists in two files of one package.
package util

fun isoDate(year: Int, month: Int, day: Int): String = "%04d-%02d-%02d".format(year, month, day)
