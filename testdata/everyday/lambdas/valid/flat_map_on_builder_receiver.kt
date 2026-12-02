// Valid: `flatMap` (two overloads chosen by the lambda's return type) called on the list being built by `buildList`.
package shop.catalog

fun expandTags(extra: List<String>): List<String> = buildList {
    add("sale")
    add("new")
    val expanded = flatMap { tag -> extra.map { "$tag-$it" } }
    addAll(expanded)
}

fun tagLengths(extra: List<String>): List<Int> {
    val tags = buildList {
        add("sale")
        flatMap { extra }
    }
    return tags.map { it.length }
}

fun main() {
    println(expandTags(listOf("eu", "us")))
    println(tagLengths(listOf("eu")))
}
