// A public class extends a private one.
package views

private open class BaseView(val id: Int)

class ListView(id: Int) : BaseView(id)
