//! The daemon's open-file budget: at boot it raises its soft `RLIMIT_NOFILE`
//! as high as the hard limit and the platform cap allow, so the file watcher
//! has room for every folder. An inherited limit is never lowered, and a
//! failure is logged and ignored.

/// Raise the soft open-file limit toward the hard limit, logging the before
/// and after once. Never lowers it, never fails the boot.
#[cfg(unix)]
pub fn raise_open_file_limit() {
    use rlimit::Resource;

    let (soft, hard) = match Resource::NOFILE.get() {
        Ok(limits) => limits,
        Err(error) => {
            tracing::warn!(%error, "could not read the open-file limit; keeping the inherited one");
            return;
        }
    };
    tracing::info!(soft, hard, "open-file limit at boot");
    if soft >= hard {
        tracing::info!(soft, "soft open-file limit already at the hard limit");
        return;
    }
    // `u64::MAX` asks for "as high as allowed"; if the platform cap lies below
    // the inherited soft limit, the inherited limit is put back.
    match rlimit::increase_nofile_limit(u64::MAX) {
        Ok(now) if now > soft => tracing::info!(soft = now, "raised the soft open-file limit"),
        Ok(now) if now == soft => {
            tracing::info!(soft, "soft open-file limit already at the platform cap");
        }
        Ok(cap) => match Resource::NOFILE.set(soft, hard) {
            Ok(()) => {
                tracing::info!(
                    soft,
                    cap,
                    "inherited soft open-file limit is above the platform cap; keeping it"
                );
            }
            Err(error) => {
                tracing::warn!(%error, soft = cap, inherited = soft, "could not restore the inherited open-file limit; running under the platform cap");
            }
        },
        Err(error) => {
            tracing::warn!(%error, soft, "could not raise the open-file limit; keeping the inherited one");
        }
    }
}

/// Windows has no `RLIMIT_NOFILE`: nothing to raise.
#[cfg(not(unix))]
pub fn raise_open_file_limit() {}

#[cfg(all(test, unix))]
mod tests {
    use super::raise_open_file_limit;

    #[test]
    fn raise_leaves_soft_at_or_above_where_it_was_and_never_above_hard() {
        let (soft_before, hard_before) = rlimit::Resource::NOFILE.get().expect("getrlimit");
        raise_open_file_limit();
        let (soft_after, hard_after) = rlimit::Resource::NOFILE.get().expect("getrlimit");
        assert!(soft_after >= soft_before, "{soft_after} < {soft_before}");
        assert!(soft_after <= hard_after, "{soft_after} > {hard_after}");
        assert_eq!(hard_after, hard_before, "the hard limit is never touched");
    }
}
