//! Areas are parts of a map that doors separate. Those that open doors
//! connect form a group, and nothing is visible from one group to another.
use alloc::vec::Vec;

pub struct Areas {
    doors: Vec<Door>,
    /// For each area, the group it is in.
    groups: Vec<u32>,
}

/// All doors between the same two areas.
struct Door {
    between: [usize; 2],
    open: u32,
}

impl Areas {
    /// All closed.
    pub fn new(count: usize) -> Self {
        Self {
            doors: Vec::new(),
            groups: (0..count as u32).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// Whether the areas are in one group. None if there is no such area.
    pub fn connected(&self, a: usize, b: usize) -> Option<bool> {
        Some(self.groups.get(a)? == self.groups.get(b)?)
    }

    /// Opens or closes one more door. None if there is no such area, or no
    /// open door to close.
    pub fn set_door(&mut self, a: usize, b: usize, open: bool) -> Option<()> {
        if a.max(b) >= self.groups.len() {
            return None;
        }
        let between = [a.min(b), a.max(b)];
        let known = self.doors.iter().position(|door| door.between == between);
        match (known, open) {
            (Some(at), true) => self.doors[at].open += 1,
            (None, true) => self.doors.push(Door { between, open: 1 }),
            (Some(at), false) => {
                self.doors[at].open -= 1;
                if self.doors[at].open == 0 {
                    self.doors.swap_remove(at);
                }
            }
            (None, false) => return None,
        }
        self.regroup();
        Some(())
    }

    fn regroup(&mut self) {
        self.groups = (0..self.groups.len() as u32).collect();
        for door in &self.doors {
            let [kept, joined] = door.between.map(|area| self.groups[area]);
            self.groups
                .iter_mut()
                .filter(|group| **group == joined)
                .for_each(|group| *group = kept);
        }
    }

    /// Every area index in the same connected group as `area`.
    pub fn group_members(&self, area: usize) -> impl Iterator<Item = usize> + '_ {
        let wanted = self.groups.get(area).copied();
        self.groups
            .iter()
            .enumerate()
            .filter_map(move |(i, &group)| (Some(group) == wanted).then_some(i))
    }

    /// Number of bytes needed to hold one bit per area.
    pub fn bitset_bytes(&self) -> usize {
        self.groups.len().div_ceil(8)
    }
}
