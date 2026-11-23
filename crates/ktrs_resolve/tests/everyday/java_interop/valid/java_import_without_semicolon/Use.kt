// The Java file has an import statement without its semicolon: kotlinc's Java parser recovers and
// still sees the class and its members.
fun label(): String = Labels.of("draft")
