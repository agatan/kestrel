@Target(AnnotationTarget.PROPERTY, AnnotationTarget.PROPERTY_GETTER) annotation class Mark
class Model { @Mark @get:Mark val text: String = "text" }
