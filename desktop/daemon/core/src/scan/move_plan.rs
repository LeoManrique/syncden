//! How the moves a walk paired are written: a node that moved on its own is
//! renamed, and a directory that moved with the nodes under it is one write
//! that carries them, the same shape the watcher gives a folder move
//! ([`crate::db::tracked_files::repoint_carried_child`]).

use std::collections::{HashMap, HashSet};

use syncden_ipc_contract::files::FileStatus;

use super::scanner::{BlindSpots, ScanRow};
use crate::db::tracked_files::{self, CarriedNode, LedgerNode};

/// One write of the moves a walk paired, from the path the ledger holds the
/// node at (`from`) to the walked row where it stands now.
#[derive(Debug)]
pub enum ScanMove<'a> {
    /// A node that moved on its own: renamed, content and all.
    Own { from: String, row: &'a ScanRow },
    /// A directory that moved with nodes under it: its rename is the write,
    /// and it carries `carried`.
    Carry {
        from: String,
        row: &'a ScanRow,
        carried: Vec<CarriedNode>,
    },
}

/// Group the `pairs` a walk made ([`super::pair_moved_nodes`]) into writes, in
/// the order of `pairs`. A node is carried when the nearest carrying directory
/// above it ([`LedgerNode::carries_what_is_under_it`]) moved it to the same
/// suffix; unpaired tracked rows under that directory go with it too, except
/// tombstones and nodes that are gone.
#[must_use]
pub fn plan_moves<'a>(
    tracked: &[LedgerNode],
    rows: &[ScanRow],
    pairs: Vec<(String, &'a ScanRow)>,
    blind: &BlindSpots,
) -> Vec<ScanMove<'a>> {
    let ledger: HashMap<&str, &LedgerNode> = tracked
        .iter()
        .map(|n| (n.relative_path.as_str(), n))
        .collect();
    let heads = heads_of(&pairs, &ledger);
    let mut carried: HashMap<String, Vec<CarriedNode>> = HashMap::new();
    for (from, row) in &pairs {
        let head = &heads[from.as_str()];
        if head != from {
            carried.entry(head.clone()).or_default().push(CarriedNode {
                from: from.clone(),
                to: row.relative_path.clone(),
                walked: Some((*row).clone()),
            });
        }
    }
    for (dir_from, node) in unpaired_carried(tracked, rows, &pairs, &ledger, blind) {
        let head = heads[dir_from.as_str()].clone();
        carried.entry(head).or_default().push(node);
    }
    pairs
        .into_iter()
        .filter(|(from, _)| heads[from.as_str()] == *from)
        .map(|(from, row)| match carried.remove(&from) {
            Some(carried) => ScanMove::Carry { from, row, carried },
            None => ScanMove::Own { from, row },
        })
        .collect()
}

/// The paired directories that carry what is under them, as old path to new
/// path.
fn dir_moves_of<'p>(
    pairs: &'p [(String, &ScanRow)],
    ledger: &HashMap<&str, &LedgerNode>,
) -> HashMap<&'p str, &'p str> {
    pairs
        .iter()
        .filter(|(from, row)| {
            row.is_directory
                && ledger
                    .get(from.as_str())
                    .is_some_and(|n| n.carries_what_is_under_it())
        })
        .map(|(from, row)| (from.as_str(), row.relative_path.as_str()))
        .collect()
}

/// The head of every pair, by its old path: the pair itself when it moved on
/// its own, else the head of the directory that carried it.
fn heads_of(
    pairs: &[(String, &ScanRow)],
    ledger: &HashMap<&str, &LedgerNode>,
) -> HashMap<String, String> {
    let dir_moves = dir_moves_of(pairs, ledger);
    // Shallowest first, so a carrying directory has its head before the
    // nodes under it ask for it.
    let mut by_depth: Vec<&(String, &ScanRow)> = pairs.iter().collect();
    by_depth.sort_by_key(|(from, _)| from.matches('/').count());
    let mut heads: HashMap<String, String> = HashMap::with_capacity(pairs.len());
    for (from, row) in by_depth {
        let deleted = ledger
            .get(from.as_str())
            .is_some_and(|n| n.status == FileStatus::PendingDelete);
        let head = match nearest_moved_dir(from, &dir_moves) {
            Some((dir_from, dir_to))
                if !deleted && moved_with(from, &row.relative_path, dir_from, dir_to) =>
            {
                heads[dir_from].clone()
            }
            _ => from.clone(),
        };
        heads.insert(from.clone(), head);
    }
    heads
}

/// The unpaired tracked rows the paired directories above them carry, each
/// with the old path of its nearest paired directory.
fn unpaired_carried(
    tracked: &[LedgerNode],
    rows: &[ScanRow],
    pairs: &[(String, &ScanRow)],
    ledger: &HashMap<&str, &LedgerNode>,
    blind: &BlindSpots,
) -> Vec<(String, CarriedNode)> {
    let dir_moves = dir_moves_of(pairs, ledger);
    let sources: HashSet<&str> = pairs.iter().map(|(from, _)| from.as_str()).collect();
    let destinations: HashSet<&str> = pairs
        .iter()
        .map(|(_, row)| row.relative_path.as_str())
        .collect();
    let tracked_paths: HashSet<&str> = tracked.iter().map(|n| n.relative_path.as_str()).collect();
    let walked: HashMap<&str, &ScanRow> =
        rows.iter().map(|r| (r.relative_path.as_str(), r)).collect();
    let mut out = Vec::new();
    for node in tracked {
        let path = node.relative_path.as_str();
        if node.status == FileStatus::PendingDelete
            || sources.contains(path)
            || walked.contains_key(path)
        {
            continue;
        }
        let Some((dir_from, dir_to)) = nearest_moved_dir(path, &dir_moves) else {
            continue;
        };
        let to = format!("{dir_to}{}", &path[dir_from.len()..]);
        if tracked_paths.contains(to.as_str()) || destinations.contains(to.as_str()) {
            continue;
        }
        let content = match carried_content(node, walked.get(to.as_str()).copied(), &to, blind) {
            UnpairedCarry::Reading(row) => Some(row),
            UnpairedCarry::PathAlone => None,
            UnpairedCarry::Not => continue,
        };
        out.push((
            dir_from.to_owned(),
            CarriedNode {
                from: path.to_owned(),
                to,
                walked: content,
            },
        ));
    }
    out
}

/// Whether an unpaired row goes with its moved directory, and with what.
enum UnpairedCarry {
    /// Carried, taking what the walk read in its place.
    Reading(ScanRow),
    /// Carried by path alone: the walk could not read it in its place.
    PathAlone,
    /// Not carried: the node is gone, or its place holds something else.
    Not,
}

/// What the unpaired `node` takes when carried to `to`, where the walk found
/// `found`.
fn carried_content(
    node: &LedgerNode,
    found: Option<&ScanRow>,
    to: &str,
    blind: &BlindSpots,
) -> UnpairedCarry {
    let ignored = node.status == FileStatus::Ignored;
    if let Some(row) = found {
        // Not when another kind stands there. An ignored row moves by path,
        // whatever the walk read in its place.
        return if row.is_directory != node.is_directory {
            UnpairedCarry::Not
        } else if ignored {
            UnpairedCarry::PathAlone
        } else {
            UnpairedCarry::Reading(row.clone())
        };
    }
    if ignored
        || blind.covers(to)
        || !tracked_files::node_was_placed(node.status, node.is_directory, &node.file_hash)
    {
        UnpairedCarry::PathAlone
    } else {
        UnpairedCarry::Not
    }
}

/// The nearest directory above `path` that moved, as `(old path, new path)`.
fn nearest_moved_dir<'m>(
    path: &str,
    dir_moves: &HashMap<&'m str, &'m str>,
) -> Option<(&'m str, &'m str)> {
    path.rmatch_indices('/')
        .find_map(|(i, _)| dir_moves.get_key_value(&path[..i]))
        .map(|(from, to)| (*from, *to))
}

/// Whether the node that moved `from -> to` went with the directory that
/// moved `dir_from -> dir_to`: the same suffix under the directory's new path.
fn moved_with(from: &str, to: &str, dir_from: &str, dir_to: &str) -> bool {
    to.strip_prefix(dir_to) == Some(&from[dir_from.len()..])
}
