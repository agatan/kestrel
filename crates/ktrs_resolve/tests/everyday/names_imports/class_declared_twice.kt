// The same DTO was declared twice in one file.
package api.dto

data class PageRequest(val page: Int, val size: Int)

data class PageResponse<T>(val items: List<T>, val total: Long)

class PageRequest(val offset: Int)
