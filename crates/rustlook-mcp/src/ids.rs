//! The ids agents work with.
//!
//! Each mailbox has a cache of its own, and message 12 exists in all of them. So that an agent
//! can never change a message of one mailbox while it means another, the ids it gets hold the
//! mailbox: those of the first one are the ids of its cache, those of the second one start at
//! a billion, and so on.

/// How many ids each mailbox has: far more than a cache ever gives out.
const SPAN: i64 = 1_000_000_000;

/// The id agents get for the row `id` of the cache of `mailbox`.
pub(crate) fn outside(mailbox: u32, id: i64) -> i64 {
    i64::from(mailbox).saturating_sub(1) * SPAN + id
}

/// The mailbox and the row of its cache an agent means by `id`.
pub(crate) fn inside(id: i64) -> Option<(u32, i64)> {
    if id < 1 {
        return None;
    }
    let mailbox = u32::try_from(id / SPAN + 1).ok()?;
    Some((mailbox, id % SPAN))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_holds_its_mailbox() {
        assert_eq!(outside(1, 12), 12);
        assert_eq!(outside(3, 12), 2_000_000_012);
        for mailbox in [1, 2, 3, 40] {
            assert_eq!(inside(outside(mailbox, 12)), Some((mailbox, 12)));
        }
        for nonsense in [0, -12, i64::MIN, i64::MAX] {
            assert_eq!(inside(nonsense), None, "{nonsense}");
        }
    }
}
