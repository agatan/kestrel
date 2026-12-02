// `lateinit` is not allowed for nullable types.
package views

class Presenter

class Screen {
    lateinit var presenter: Presenter?
}
