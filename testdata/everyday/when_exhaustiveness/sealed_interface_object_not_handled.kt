// The object `Loading` of the sealed interface has no branch.
package ui

sealed interface ViewState {
    data object Loading : ViewState
    data class Content(val items: List<String>) : ViewState
    data class Error(val message: String) : ViewState
}

fun title(state: ViewState): String = when (state) {
    is ViewState.Content -> "${state.items.size} items"
    is ViewState.Error -> state.message
}
