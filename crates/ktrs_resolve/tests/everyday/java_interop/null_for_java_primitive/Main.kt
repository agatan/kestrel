// A Java `int` parameter cannot take null.
package app

import legacy.Pager

fun firstPage(pager: Pager): String = pager.page(null)
