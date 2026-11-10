package shapes

sealed interface Shape

class Circle(val radius: Double) : Shape

class Square(val side: Double) : Shape
