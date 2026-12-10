package app.syncden.ui.components

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import app.syncden.contract.ContractCopy
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * A search field: a magnifier, [placeholder]
 * while empty, and a clear button while it holds text. The keyboard's
 * search key only closes the keyboard: the list follows every keystroke.
 */
@Composable
fun SearchField(value: String, onValueChange: (String) -> Unit, placeholder: String, modifier: Modifier = Modifier) {
    val tokens = LocalTokens.current
    val focus = LocalFocusManager.current
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        placeholder = { Text(placeholder, color = tokens.textFaint) },
        leadingIcon = { AppIconView(AppIcon.Search, tint = tokens.textMuted, size = 16.dp) },
        trailingIcon = {
            if (value.isNotEmpty()) {
                IconButton(onClick = { onValueChange("") }) {
                    AppIconView(AppIcon.X, tint = tokens.textMuted, size = 14.dp, contentDescription = ContractCopy.filesClearSearch)
                }
            }
        },
        singleLine = true,
        textStyle = TextStyle(fontSize = Metrics.fontBody),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search, autoCorrectEnabled = false),
        keyboardActions = KeyboardActions(onSearch = { focus.clearFocus() }),
        modifier = modifier.fillMaxWidth(),
    )
}
