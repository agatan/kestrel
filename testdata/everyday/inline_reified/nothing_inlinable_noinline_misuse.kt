// `noinline` applies to parameters of inline functions only.
package hooks

fun onStart(noinline hook: () -> Unit) {
    hook()
}
