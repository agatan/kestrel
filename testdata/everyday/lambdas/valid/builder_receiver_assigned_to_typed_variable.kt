// Valid: `this` of a builder lambda with a declared type fixes the builder's type argument.
fun names(): List<String> = buildList {
    val target: MutableList<String> = this
    target.add("first")
}

class Pipeline<T> {
    val stages = mutableListOf<T>()
}

fun <T> pipeline(configure: Pipeline<T>.() -> Unit): Pipeline<T> = Pipeline<T>().apply(configure)

fun register(pipeline: Pipeline<Int>) {
    pipeline.stages.add(1)
}

val numbers: Pipeline<Int> = pipeline {
    val self: Pipeline<Int> = this
    register(self)
}
