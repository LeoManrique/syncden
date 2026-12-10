/// Where an item sits in its folder: its directory, or the top of the folder.
public func inspectorLocation(of path: String) -> String {
    let directory = dirname(path)
    return directory.isEmpty ? ContractCopy.filesTopOfFolder : directory
}

/// Where an item sits among every folder's: the folder's name, then the
/// directory inside it, or the name alone at the folder's top.
public func folderLocation(folder: String, directory: String) -> String {
    directory.isEmpty ? folder : fillCopy(ContractCopy.activityLocation, ["folder": folder, "directory": directory])
}
