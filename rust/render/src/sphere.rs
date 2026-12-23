//! Round volumes around things: do two touch, and what is one that holds both.
use crate::vector::{Vec3, dot, minus, square_root};

/// A ball: where its middle is and how far it reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub at: Vec3,
    pub radius: f32,
}

impl Ball {
    /// Whether the two overlap or touch. A ball with a number-less place or
    /// reach touches nothing.
    pub fn touches(self, other: Ball) -> bool {
        let way = minus(self.at, other.at);
        let reach = self.radius + other.radius;
        dot(way, way) <= reach * reach
    }

    /// A ball that holds both: the middle halfway between, as far as half the
    /// distance plus the larger reach (a bit more than needed, as it always was).
    pub fn around(self, other: Ball) -> Ball {
        let at = [0, 1, 2].map(|i| self.at[i] * 0.5 + 0.5 * other.at[i]);
        let half = square_root(dot(minus(self.at, other.at), minus(self.at, other.at))) * 0.5;
        // The larger by comparison, so that a reach that is not a number loses.
        let larger = if self.radius > other.radius {
            self.radius
        } else {
            other.radius
        };
        Ball {
            at,
            radius: half + larger,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ball(x: f32, radius: f32) -> Ball {
        Ball {
            at: [x, 0.0, 0.0],
            radius,
        }
    }

    #[test]
    fn touching_counts() {
        assert!(ball(0.0, 1.0).touches(ball(2.0, 1.0)));
        assert!(!ball(0.0, 1.0).touches(ball(2.5, 1.0)));
        assert!(!ball(0.0, f32::NAN).touches(ball(0.0, 1.0)));
    }

    #[test]
    fn around_holds_both() {
        let b = ball(0.0, 1.0).around(ball(4.0, 3.0));
        assert_eq!(b, ball(2.0, 5.0));
    }
}
