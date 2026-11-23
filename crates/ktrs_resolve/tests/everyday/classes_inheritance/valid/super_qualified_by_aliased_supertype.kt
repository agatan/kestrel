// The supertype is written through a type alias, and `super<...>` names it by the class itself
// and by another alias: all of them are the declared supertype.
open class Screen {
    open fun render(): String = "screen"
}

open class Panel<T> {
    open fun render(): String = "panel"
}

typealias BaseScreen = Screen
typealias AnyScreen = Screen
typealias BasePanel<T> = Panel<T>

class Dashboard : BaseScreen() {
    override fun render(): String = super<Screen>.render() + super<AnyScreen>.render() + super<BaseScreen>.render()
}

class Sidebar<T> : BasePanel<T>() {
    override fun render(): String = super<Panel>.render() + super<BasePanel>.render()
}
