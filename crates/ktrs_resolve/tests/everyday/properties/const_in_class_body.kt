// `const` is only allowed at top level, in objects and in companion objects.
package paging

class Pager {
    const val DEFAULT_PAGE_SIZE = 20

    fun pages(total: Int): Int = (total + DEFAULT_PAGE_SIZE - 1) / DEFAULT_PAGE_SIZE
}
