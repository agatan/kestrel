// Valid: get(Object) declared abstract in a Java Map implementation and implemented in its subclass.
class ButtonLabels : TextLabels()

fun title(labels: ButtonLabels): String = labels["title"] ?: "untitled"
