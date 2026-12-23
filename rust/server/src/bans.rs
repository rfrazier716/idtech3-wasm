//! The ban list: which addresses the server turns away, and how the
//! operator's `banaddr`, `exceptaddr`, `bandel` and `exceptdel` commands
//! change it.
//!
//! A ban names a network: an address and how many leading bits of it count
//! (the subnet). An exception is the same shape and overrules bans. An
//! address is turned away when some ban covers it and no exception does.
//!
//! - Loopback addresses match every loopback entry whatever the subnet;
//!   the other kinds (bots, broadcast) never match.
//! - A subnet outside 0..=32 (IPv4) or 0..=128 (IPv6) means the whole
//!   address when compared.
//! - A new entry is refused when an older entry of the same or a wider
//!   subnet already covers it (a ban is covered by any entry, an exception
//!   only by an exception), and an exception is refused when it would
//!   cover an existing ban of the same or a narrower subnet. Otherwise it
//!   sweeps away the narrower entries it covers (exceptions only if it is
//!   an exception itself).
//! - Deleting by address lifts every entry of the right kind that is as
//!   narrow as the one named and inside it; deleting by number counts
//!   entries of the right kind only.

/// What kind of address an entry or a visitor has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// A bot, a broadcast or anything else that has no network.
    Other,
    Loopback,
    V4,
    V6,
}

/// An address without its port: the family and up to 16 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
    pub family: Family,
    pub bytes: [u8; 16],
}

/// One entry of the list.
#[derive(Clone, Copy, Debug)]
pub struct Ban {
    pub address: Address,
    pub subnet: i32,
    pub exception: bool,
}

/// Whether two addresses are in the same network of `subnet` leading bits.
pub fn same_network(a: &Address, b: &Address, subnet: i32) -> bool {
    if a.family != b.family {
        return false;
    }
    let (width, bits) = match a.family {
        Family::Loopback => return true,
        Family::V4 => (4, 32),
        Family::V6 => (16, 128),
        Family::Other => return false,
    };
    let subnet = if (0..=bits).contains(&subnet) {
        subnet
    } else {
        bits
    };
    let whole = (subnet >> 3) as usize;
    let rest = subnet & 7;
    if a.bytes[..whole.min(width)] != b.bytes[..whole.min(width)] {
        return false;
    }
    if rest == 0 {
        return true;
    }
    let mask = (((1u16 << rest) - 1) << (8 - rest)) as u8;
    a.bytes[whole] & mask == b.bytes[whole] & mask
}

fn covers(list: &[Ban], visitor: &Address, exception: bool) -> bool {
    list.iter()
        .any(|ban| ban.exception == exception && same_network(&ban.address, visitor, ban.subnet))
}

/// Whether the server turns this address away.
pub fn is_banned(list: &[Ban], visitor: &Address) -> bool {
    !covers(list, visitor, true) && covers(list, visitor, false)
}

/// What the list says to a new entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BanVerdict {
    /// Goes in (after the entries `swept` names are removed).
    Accepted,
    /// The entry at this index already covers it.
    Covered(usize),
    /// A new exception would cover the ban at this index.
    Covers(usize),
}

/// Whether `new` may be added, and what it would replace.
pub fn judge(list: &[Ban], new: &Ban) -> BanVerdict {
    for (at, old) in list.iter().enumerate() {
        if old.subnet <= new.subnet
            && (old.exception || !new.exception)
            && same_network(&old.address, &new.address, old.subnet)
        {
            return BanVerdict::Covered(at);
        }
        if old.subnet >= new.subnet
            && !old.exception
            && new.exception
            && same_network(&old.address, &new.address, new.subnet)
        {
            return BanVerdict::Covers(at);
        }
    }
    BanVerdict::Accepted
}

/// Whether the entry `old` goes when `new` is added.
pub fn swept(old: &Ban, new: &Ban) -> bool {
    old.subnet > new.subnet
        && (!old.exception || new.exception)
        && same_network(&old.address, &new.address, new.subnet)
}

/// Whether the entry `old` goes when the operator deletes `address/subnet`
/// from the bans (`exception` false) or the exceptions (true).
pub fn lifted(old: &Ban, address: &Address, subnet: i32, exception: bool) -> bool {
    old.exception == exception
        && old.subnet >= subnet
        && same_network(&old.address, address, subnet)
}

/// The index of the `number`th (counting from one) entry of the kind.
pub fn nth(list: &[Ban], exception: bool, number: i32) -> Option<usize> {
    let number = usize::try_from(number).ok().filter(|&n| n > 0)?;
    list.iter()
        .enumerate()
        .filter(|(_, ban)| ban.exception == exception)
        .nth(number - 1)
        .map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(a: u8, b: u8, c: u8, d: u8) -> Address {
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&[a, b, c, d]);
        Address {
            family: Family::V4,
            bytes,
        }
    }
    fn ban(address: Address, subnet: i32, exception: bool) -> Ban {
        Ban {
            address,
            subnet,
            exception,
        }
    }

    #[test]
    fn subnets_compare_leading_bits() {
        assert!(same_network(&v4(10, 1, 2, 3), &v4(10, 1, 9, 9), 16));
        assert!(!same_network(&v4(10, 1, 2, 3), &v4(10, 1, 9, 9), 24));
        assert!(same_network(&v4(10, 1, 0x80, 0), &v4(10, 1, 0xff, 1), 17));
        assert!(!same_network(&v4(10, 1, 0x80, 0), &v4(10, 1, 0x7f, 1), 17));
        // out of range means the whole address
        assert!(!same_network(&v4(1, 2, 3, 4), &v4(1, 2, 3, 5), 99));
        assert!(same_network(&v4(1, 2, 3, 4), &v4(200, 2, 3, 5), 0));
    }

    #[test]
    fn exceptions_overrule_bans() {
        let list = [
            ban(v4(10, 0, 0, 0), 8, false),
            ban(v4(10, 1, 0, 0), 16, true),
        ];
        assert!(is_banned(&list, &v4(10, 2, 0, 1)));
        assert!(!is_banned(&list, &v4(10, 1, 0, 1)));
        assert!(!is_banned(&list, &v4(11, 0, 0, 1)));
    }

    #[test]
    fn wider_entries_refuse_narrower_ones() {
        let list = [ban(v4(10, 0, 0, 0), 8, false)];
        assert_eq!(
            judge(&list, &ban(v4(10, 1, 0, 0), 16, false)),
            BanVerdict::Covered(0)
        );
        assert_eq!(
            judge(&list, &ban(v4(10, 1, 0, 0), 16, true)),
            BanVerdict::Accepted
        );
        assert_eq!(
            judge(&list, &ban(v4(10, 0, 0, 0), 8, true)),
            BanVerdict::Covers(0)
        );
    }

    #[test]
    fn numbering_counts_one_kind() {
        let list = [
            ban(v4(1, 0, 0, 0), 8, false),
            ban(v4(2, 0, 0, 0), 8, true),
            ban(v4(3, 0, 0, 0), 8, false),
        ];
        assert_eq!(nth(&list, false, 2), Some(2));
        assert_eq!(nth(&list, true, 1), Some(1));
        assert_eq!(nth(&list, true, 2), None);
        assert_eq!(nth(&list, false, 0), None);
    }
}
