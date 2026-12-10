//! The relay poll cursor: the `since` watermark the relay returns as
//! `next_since`, plus the ids above it already turned into a reconcile, so
//! notifications the relay offers again are not reconciled twice.

use std::collections::BTreeSet;

use crate::relay::wire::SyncNotification;

/// The poll loop's cursor: the `since` to send next, plus the notification ids
/// above it that have already been reconciled.
#[derive(Debug, Default)]
pub struct PollCursor {
    since: i64,
    applied: BTreeSet<i64>,
}

impl PollCursor {
    /// A cursor at the start of the queue: the first poll of a process asks for
    /// everything the relay still holds (`since = 0`).
    pub fn new() -> Self {
        Self::default()
    }

    /// What the next poll must send as `since`.
    pub fn since(&self) -> i64 {
        self.since
    }

    /// Folds one poll response in and returns the distinct folder ids of the
    /// notifications not seen before, in arrival order. The cursor never moves
    /// backwards.
    pub fn absorb(&mut self, notifications: &[SyncNotification], next_since: i64) -> Vec<String> {
        let mut folders: Vec<String> = Vec::new();
        for n in notifications {
            // `insert` is the check and the record in one: false means this
            // exact notification already produced a reconcile.
            if !self.applied.insert(n.id) {
                continue;
            }
            if !folders.iter().any(|f| f == &n.folder_id) {
                folders.push(n.folder_id.clone());
            }
        }
        if next_since > self.since {
            self.since = next_since;
        }
        self.applied.retain(|id| *id > self.since);
        folders
    }

    /// Start again from `next_since`, forgetting every remembered id. The answer
    /// to the relay's `reset`, after which the caller reconciles every folder;
    /// the one path that may move the cursor backwards.
    pub fn reset(&mut self, next_since: i64) {
        self.since = next_since;
        self.applied.clear();
    }

    /// How many ids the cursor is still remembering.
    #[cfg(test)]
    fn remembered(&self) -> usize {
        self.applied.len()
    }
}

#[cfg(test)]
mod tests {
    use super::PollCursor;
    use crate::relay::wire::SyncNotification;

    /// One poll notification. `file_identity_id` and `created_at` are read for
    /// logging only, so the cursor's tests do not set them.
    fn note(id: i64, folder: &str) -> SyncNotification {
        SyncNotification {
            id,
            folder_id: folder.to_owned(),
            ..SyncNotification::default()
        }
    }

    #[test]
    fn a_fresh_cursor_polls_from_the_start_of_the_queue() {
        assert_eq!(PollCursor::new().since(), 0);
    }

    #[test]
    fn a_new_notification_yields_its_folder_and_advances_the_cursor() {
        let mut cursor = PollCursor::new();
        assert_eq!(
            cursor.absorb(&[note(7, "docs")], 7),
            vec!["docs".to_owned()]
        );
        assert_eq!(cursor.since(), 7);
    }

    #[test]
    fn one_folder_changed_twice_in_one_poll_reconciles_once() {
        let mut cursor = PollCursor::new();
        let folders = cursor.absorb(&[note(1, "docs"), note(2, "docs"), note(3, "pics")], 3);
        assert_eq!(folders, vec!["docs".to_owned(), "pics".to_owned()]);
    }

    #[test]
    fn a_notification_re_offered_inside_the_grace_window_is_not_reconciled_again() {
        let mut cursor = PollCursor::new();
        // The row is younger than the commit grace, so the relay holds the
        // cursor below it and offers it again next poll.
        assert_eq!(
            cursor.absorb(&[note(9, "docs")], 0),
            vec!["docs".to_owned()]
        );
        assert_eq!(cursor.since(), 0);
        assert!(
            cursor.absorb(&[note(9, "docs")], 0).is_empty(),
            "a re-offered notification must not reconcile its folder twice"
        );
        // And once it ages out, the cursor passes it and nothing is re-sent.
        assert!(cursor.absorb(&[], 9).is_empty());
        assert_eq!(cursor.since(), 9);
    }

    #[test]
    fn a_second_change_to_a_re_offered_folder_still_reconciles_it() {
        let mut cursor = PollCursor::new();
        assert_eq!(
            cursor.absorb(&[note(9, "docs")], 0),
            vec!["docs".to_owned()]
        );
        // Same folder, a new row: the folder has changed again since the
        // reconcile, so it must run again.
        assert_eq!(
            cursor.absorb(&[note(9, "docs"), note(10, "docs")], 0),
            vec!["docs".to_owned()]
        );
    }

    #[test]
    fn a_notification_held_below_the_cursor_survives_a_poll_that_skipped_it() {
        // id 11 commits after id 12, so the poll that sees 12 must not carry
        // the cursor past 11.
        let mut cursor = PollCursor::new();
        assert_eq!(
            cursor.absorb(&[note(12, "pics")], 10),
            vec!["pics".to_owned()]
        );
        assert_eq!(cursor.since(), 10, "the cursor may not pass the held id 11");
        assert_eq!(
            cursor.absorb(&[note(11, "docs"), note(12, "pics")], 12),
            vec!["docs".to_owned()],
            "the late commit reconciles its folder, the re-offered one does not"
        );
    }

    #[test]
    fn the_cursor_never_moves_backwards() {
        let mut cursor = PollCursor::new();
        cursor.absorb(&[note(50, "docs")], 50);
        cursor.absorb(&[], 12);
        assert_eq!(cursor.since(), 50);
    }

    #[test]
    fn an_empty_poll_advances_the_cursor() {
        let mut cursor = PollCursor::new();
        assert!(cursor.absorb(&[], 31).is_empty());
        assert_eq!(cursor.since(), 31);
    }

    #[test]
    fn a_reset_moves_the_cursor_to_the_relays_floor_and_forgets_everything() {
        let mut cursor = PollCursor::new();
        // A row inside the grace window: remembered, the cursor held below it.
        cursor.absorb(&[note(9, "docs")], 0);
        assert_eq!(cursor.remembered(), 1);

        // The relay's retention sweep has passed id 9; the floor is 40.
        cursor.reset(40);
        assert_eq!(cursor.since(), 40);
        assert_eq!(
            cursor.remembered(),
            0,
            "a reset is answered by reconciling every folder, so no applied id is worth keeping"
        );
    }

    #[test]
    fn a_reset_may_move_the_cursor_backwards() {
        // The relay is the authority on its own queue. `absorb` still never
        // moves backwards.
        let mut cursor = PollCursor::new();
        cursor.absorb(&[note(500, "docs")], 500);
        cursor.reset(12);
        assert_eq!(cursor.since(), 12);
    }

    #[test]
    fn ids_at_or_below_the_cursor_are_forgotten() {
        let mut cursor = PollCursor::new();
        for id in 1..=100 {
            cursor.absorb(&[note(id, "docs")], 0);
        }
        assert_eq!(cursor.remembered(), 100, "nothing is committed yet");
        cursor.absorb(&[], 98);
        assert_eq!(
            cursor.remembered(),
            2,
            "only the ids still inside the overlap window are kept"
        );
        cursor.absorb(&[], 100);
        assert_eq!(cursor.remembered(), 0);
    }
}
