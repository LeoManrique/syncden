package app.syncden.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.syncden.contract.ContractCopy
import app.syncden.ui.dirname
import app.syncden.ui.fillCopy
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * The inspector: the details of what is picked in a list, in a bottom sheet
 * over it. "Details" heads [content], which scrolls inside the sheet. A swipe
 * down, a tap outside or Back closes it through [onDismiss].
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun InspectorSheet(onDismiss: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    val tokens = LocalTokens.current
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = tokens.bgElevated,
        contentColor = tokens.textPrimary,
        dragHandle = { BottomSheetDefaults.DragHandle(color = tokens.surfaceBorderStrong) },
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(start = Metrics.pagePadding, end = Metrics.pagePadding, bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text(ContractCopy.filesDetails, color = tokens.textPrimary, fontSize = Metrics.fontTitle, fontWeight = FontWeight.SemiBold)
            content()
        }
    }
}

/** The inspected item: its [icon] in a tile, its [name], selectable, and where it sits. */
@Composable
fun InspectorHeader(icon: AppIcon, name: String, location: String) {
    val tokens = LocalTokens.current
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(
            modifier = Modifier.size(36.dp).clip(RoundedCornerShape(Metrics.radiusControl + 2.dp)).background(tokens.surfaceHover),
            contentAlignment = Alignment.Center,
        ) {
            AppIconView(icon, tint = tokens.textSecondary, size = 16.dp)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            SelectionContainer {
                Text(
                    name,
                    color = tokens.textPrimary,
                    fontSize = Metrics.fontBody,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    overflow = TextOverflow.MiddleEllipsis,
                )
            }
            Text(location, color = tokens.textMuted, fontSize = Metrics.fontCaption, maxLines = 2, overflow = TextOverflow.MiddleEllipsis)
        }
    }
}

/** One fact of an inspector: [label] at the start, [value] at the end. */
@Composable
fun KeyValueRow(label: String, value: String) {
    val tokens = LocalTokens.current
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(label, color = tokens.textMuted, fontSize = Metrics.fontLabel, maxLines = 1)
        Text(
            value,
            color = tokens.textSecondary,
            fontSize = Metrics.fontLabel,
            textAlign = TextAlign.End,
            maxLines = 1,
            overflow = TextOverflow.MiddleEllipsis,
            modifier = Modifier.weight(1f),
        )
    }
}

/** One of the inspector's groups, under its small capitalised [title]. */
@Composable
fun InspectorGroup(title: String, content: @Composable ColumnScope.() -> Unit) {
    val tokens = LocalTokens.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            title.uppercase(),
            color = tokens.textFaint,
            fontSize = Metrics.fontCaption,
            fontWeight = FontWeight.Medium,
            letterSpacing = 0.5.sp,
        )
        content()
    }
}

/** Where an item sits in its folder: its directory, or the top of the folder. */
fun inspectorLocation(path: String): String = dirname(path).ifEmpty { ContractCopy.filesTopOfFolder }

/**
 * Where an item sits among every folder's: the [folder]'s name, then the
 * [directory] inside it when it is not at the top ("tesis › chapters").
 */
fun folderLocation(folder: String, directory: String): String =
    if (directory.isEmpty()) folder else fillCopy(ContractCopy.activityLocation, "folder" to folder, "directory" to directory)
