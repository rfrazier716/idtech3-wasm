/// Entities a stock guest and the stock protocol can address. The
/// engine's capacity is a runtime value; this is only its default.
pub const DEFAULT_ENTITY_CAPACITY: u32 = 1024;

/// An entity number known to be below the capacity it was checked against.
///
/// There is no generation counter: guests reuse numbers, and the reuse is
/// observable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityNum(u32);

impl EntityNum {
    /// Stock number for "no entity".
    pub const NONE: Self = Self(DEFAULT_ENTITY_CAPACITY - 1);
    /// Stock number for the world itself.
    pub const WORLD: Self = Self(DEFAULT_ENTITY_CAPACITY - 2);

    /// `None` if a guest-supplied number is negative or not below `capacity`.
    pub const fn new(raw: i32, capacity: u32) -> Option<Self> {
        if raw >= 0 && (raw as u32) < capacity {
            Some(Self(raw as u32))
        } else {
            None
        }
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    /// Position in an engine-side array that is dense by entity number.
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_numbers_outside_the_capacity() {
        assert_eq!(EntityNum::new(-1, DEFAULT_ENTITY_CAPACITY), None);
        assert_eq!(EntityNum::new(i32::MIN, u32::MAX), None);
        assert_eq!(EntityNum::new(1024, DEFAULT_ENTITY_CAPACITY), None);
        assert_eq!(EntityNum::new(0, 0), None);
        let last = EntityNum::new(1023, DEFAULT_ENTITY_CAPACITY).unwrap();
        assert_eq!(last.index(), 1023);
    }

    #[test]
    fn capacity_is_a_runtime_value() {
        assert_eq!(EntityNum::new(5000, 10_240).unwrap().get(), 5000);
    }
}
