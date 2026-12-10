package app.syncden.storage

import android.content.Context
import android.os.storage.StorageManager
import java.io.File
import java.io.IOException
import java.nio.file.AccessDeniedException
import java.nio.file.FileAlreadyExistsException
import java.nio.file.Files
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * The phone's shared storage (`/storage/emulated/0`) as the folder picker
 * walks it, by raw path under All files access. It never offers [root] itself,
 * `Android` at the root, dot-folders, or names with outer spaces.
 * The picker is the only guard on where a folder may live, since the core accepts any existing
 * directory that overlaps no other folder.
 */
class SharedStorage(val root: File) {
    fun isRoot(dir: File): Boolean = dir == root

    /** The folders [dir] offers, case-insensitively sorted; `null` when it cannot be listed. */
    suspend fun subfolders(dir: File): List<File>? =
        withContext(Dispatchers.IO) {
            dir.listFiles()
                ?.filter { it.isDirectory && isOffered(dir, it.name) }
                ?.sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.name })
        }

    /**
     * Why [name] cannot be a new folder in [parent] beside [siblings], or
     * `null` when it can. The name must also sync to Windows, so it keeps to
     * what FAT allows.
     */
    fun newFolderProblem(parent: File, name: String, siblings: List<File>): String? =
        when {
            name.isBlank() -> "Enter a name."
            name.trim() != name -> "A name can't start or end with a space."
            name.startsWith('.') -> "A name can't start with a dot."
            name.endsWith('.') -> "A name can't end with a dot."
            name.any { it < ' ' || it == '\u007f' || it in FORBIDDEN } ->
                "A name can't contain any of $FORBIDDEN."
            name.encodeToByteArray().size > MAX_NAME_BYTES -> "That name is too long."
            isRoot(parent) && name.equals(ANDROID, ignoreCase = true) -> "That name is Android's own."
            siblings.any { it.name.equals(name, ignoreCase = true) } -> "There is already a folder with that name here."
            else -> null
        }

    /**
     * Create the folder [name] in [parent] and return it.
     *
     * @throws IOException with a message for the user when it cannot be made.
     */
    suspend fun createFolder(parent: File, name: String): File =
        withContext(Dispatchers.IO) {
            try {
                Files.createDirectory(File(parent, name).toPath()).toFile()
            } catch (e: FileAlreadyExistsException) {
                throw IOException("Something named $name is already here.", e)
            } catch (e: AccessDeniedException) {
                throw IOException("Android refused to create a folder here.", e)
            }
        }

    private fun isOffered(parent: File, name: String): Boolean =
        !name.startsWith('.') && name.trim() == name && !(isRoot(parent) && name == ANDROID)

    companion object {
        /** The phone's own shared storage, or `null` while it is not mounted. */
        fun primary(context: Context): SharedStorage? =
            context.getSystemService(StorageManager::class.java)
                .primaryStorageVolume
                .directory
                ?.let(::SharedStorage)

        private const val ANDROID = "Android"
        private const val FORBIDDEN = "\"*/:<>?\\|"
        private const val MAX_NAME_BYTES = 255
    }
}
