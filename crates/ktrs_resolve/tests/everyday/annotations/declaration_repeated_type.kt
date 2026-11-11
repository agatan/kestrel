@Target(AnnotationTarget.TYPE) annotation class Mark
fun read(value: @Mark @Mark String) = value
