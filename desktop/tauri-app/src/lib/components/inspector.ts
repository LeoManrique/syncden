import { ContractCopy } from '@syncden/ui/contract/copy'
import { dirname, fillCopy } from '@syncden/ui/utils/format'

// Where an item sits in its folder: its directory, or the top of the folder.
export function inspectorLocation(path: string): string {
  return dirname(path) || ContractCopy.filesTopOfFolder
}

// Where an item sits among every folder's: the folder's name, then the
// directory inside it, or the name alone at the folder's top.
export function folderLocation(folder: string, directory: string): string {
  return directory ? fillCopy(ContractCopy.activityLocation, { folder, directory }) : folder
}
