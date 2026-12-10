import Foundation
import Testing
@testable import SyncdenKit

private func file(_ path: String, folder: String = "notes", status: FileStatus = .synced,
                  reason: FailReason? = nil) -> TrackedFile {
    TrackedFile(
        id: 0, relative_path: path, sync_folder: folder, status: status, file_size: 1,
        last_modified: "", file_hash: "", retry_count: 0, next_retry_at: nil, old_path: nil,
        is_directory: nil, fail_reason: reason, fail_detail: nil
    )
}

private func names(_ rows: [(node: TreeNode<TrackedFile>, depth: Int)]) -> [String] {
    rows.map { "\($0.depth):\($0.node.name)" }
}

@Test func aClosedDirectoryHidesWhatItHolds() {
    let roots = FileIndex([file("a.md"), file("docs/b.md")]).trees["notes"]?.children ?? []
    #expect(names(visibleRows(roots, expanded: [])) == ["0:docs", "0:a.md"])
}

@Test func anOpenDirectoryShowsWhatItHoldsOneLevelDeeper() {
    let roots = FileIndex([file("a.md"), file("docs/b.md"), file("docs/old/c.md")]).trees["notes"]?.children ?? []
    let open: Set<String> = [treeKey(folder: "notes", path: "docs")]
    #expect(names(visibleRows(roots, expanded: open)) == ["0:docs", "1:old", "1:b.md", "0:a.md"])
}

@Test func aFileOpensEveryDirectoryItSitsIn() {
    let keys = FileRef(folderId: "notes", path: "docs/old/c.md").directoryKeys
    let roots = FileIndex([file("docs/old/c.md")]).trees["notes"]?.children ?? []
    #expect(names(visibleRows(roots, expanded: Set(keys))) == ["0:docs", "1:old", "2:c.md"])
}

@Test func aParkedUploadReadsTooLarge() {
    #expect(FileStatusCopy.label(.errorUpload, reason: .fileTooLarge) == ContractCopy.tooLarge)
    #expect(FileStatusCopy.label(.errorUpload, reason: nil) == ContractCopy.fileStatusErrorUpload)
}
