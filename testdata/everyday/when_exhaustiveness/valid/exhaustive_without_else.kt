// Valid: `when` expressions over enums, sealed types and Boolean covering every case.
package payments

enum class PaymentState { PENDING, PAID, FAILED }

sealed interface ViewState {
    data object Loading : ViewState
    data class Content(val items: List<String>) : ViewState
    sealed class Problem : ViewState
    class Offline : Problem()
    class Denied(val reason: String) : Problem()
}

fun label(state: PaymentState): String = when (state) {
    PaymentState.PENDING -> "pending"
    PaymentState.PAID, PaymentState.FAILED -> "done"
}

fun title(state: ViewState): String = when (state) {
    ViewState.Loading -> "loading"
    is ViewState.Content -> "${state.items.size} items"
    is ViewState.Offline -> "offline"
    is ViewState.Denied -> state.reason
}

fun short(state: ViewState): String = when (state) {
    is ViewState.Problem -> "problem"
    is ViewState.Loading, is ViewState.Content -> "fine"
}

fun render(enabled: Boolean): String = when (enabled) {
    true -> "on"
    false -> "off"
}
