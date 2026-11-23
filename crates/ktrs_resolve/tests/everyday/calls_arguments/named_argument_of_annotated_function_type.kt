// The callback's parameter is named through `@ParameterName`; it is called without its argument
// and then with a named argument, which function types do not allow.
class Button(val onClick: Button.(@ParameterName("clicks") Int) -> Unit)

fun press(button: Button) {
    button.onClick(button)
    button.onClick(button, clicks = 2)
}
