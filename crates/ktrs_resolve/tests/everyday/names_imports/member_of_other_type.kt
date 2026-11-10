// `size` does not exist on String (that is `length`).
package limits

fun fits(comment: String, tags: List<String>): Boolean = comment.size <= 280 && tags.size <= 5
