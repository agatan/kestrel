// `this[0] += ...` inside `buildList` needs the element type for `plus`, but nothing outside the
// lambda gives it and the builder's element type is not fixed yet at that point.
fun greet() {
    val greeting = buildList {
        add("Hello")
        this[0] += ", world"
    }
    println(greeting)
}
