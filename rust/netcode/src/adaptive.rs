//! A prefix code that both sides rebuild after every symbol, so no table has
//! to be sent (Sayood, "Introduction to Data Compression", adaptive Huffman).
//!
//! Which of several equally good trees results is visible on the wire, so
//! the tie-breaking rules in [`Tree::count`] are part of the format.
use alloc::{vec, vec::Vec};

type NodeId = u16;

struct Node {
    weight: u32,
    parent: Option<NodeId>,
    /// Position in [`Tree::ranking`].
    rank: usize,
    content: Content,
}

#[derive(Clone, Copy)]
pub(crate) enum Content {
    /// Stands for all bytes that have not occurred yet.
    Escape,
    Byte(u8),
    /// Children for a 0 and a 1 bit.
    Branch([NodeId; 2]),
}

pub(crate) struct Tree {
    nodes: Vec<Node>,
    /// All nodes by falling weight. The escape is always last.
    ranking: Vec<NodeId>,
    leaves: [Option<NodeId>; 256],
    root: NodeId,
}

/// The escape is created first and never moves in `nodes`.
const ESCAPE: NodeId = 0;

impl Tree {
    pub(crate) fn new() -> Self {
        let escape = Node {
            weight: 0,
            parent: None,
            rank: 0,
            content: Content::Escape,
        };
        Self {
            nodes: vec![escape],
            ranking: vec![ESCAPE],
            leaves: [None; 256],
            root: ESCAPE,
        }
    }

    /// Follows `bits` from the root. `None` if they end before a leaf.
    pub(crate) fn find(&self, mut bits: impl Iterator<Item = bool>) -> Option<Content> {
        let mut at = self.root;
        while let Content::Branch(children) = self.node(at).content {
            at = children[usize::from(bits.next()?)];
        }
        Some(self.node(at).content)
    }

    /// Code word, first bit lowest, and length; for the escape if `byte` is
    /// `None`. `None` if the byte has not occurred yet.
    pub(crate) fn code(&self, byte: Option<u8>) -> Option<(u64, usize)> {
        let mut at = match byte {
            Some(byte) => self.leaves[usize::from(byte)]?,
            None => ESCAPE,
        };
        // Depth grows with the logarithm of the total weight, so 64 is plenty.
        let (mut code, mut len) = (0, 0);
        while let Some(parent) = self.node(at).parent {
            let Content::Branch([_, one]) = self.node(parent).content else {
                break;
            };
            code = code << 1 | u64::from(one == at);
            len += 1;
            at = parent;
        }
        Some((code, len))
    }

    /// Takes note of one more occurrence of `byte`.
    pub(crate) fn count(&mut self, byte: u8) {
        let mut next = match self.leaves[usize::from(byte)] {
            Some(leaf) => Some(leaf),
            None => self.grow(byte),
        };
        // Before a node gains weight it takes the place of the highest ranked
        // node of equal weight, which keeps the ranking sorted.
        let mut above_parent = None;
        while let Some(id) = next {
            let weight = self.node(id).weight;
            let highest = self
                .ranking
                .partition_point(|&n| self.node(n).weight > weight);
            let highest = self.ranking[highest];
            if highest != id {
                if Some(highest) == self.node(id).parent {
                    // Its sibling is the weightless escape. A node cannot take
                    // its parent's place, only its rank for the moment.
                    above_parent = Some((id, highest));
                } else {
                    self.exchange_subtrees(highest, id);
                }
                self.exchange_ranks(highest, id);
            }
            self.node_mut(id).weight += 1;
            next = self.node(id).parent;
        }
        if let Some((id, parent)) = above_parent {
            self.exchange_ranks(id, parent);
        }
    }

    /// Puts a branch to the escape and a leaf for `byte` where the escape
    /// was. Returns the branch's parent, whose weight is now out of date.
    fn grow(&mut self, byte: u8) -> Option<NodeId> {
        let branch = self.nodes.len() as NodeId;
        let leaf = branch + 1;
        let parent = self.node(ESCAPE).parent;
        let rank = self.ranking.len() - 1;
        let content = Content::Branch([ESCAPE, leaf]);
        self.nodes.push(Node {
            weight: 1,
            parent,
            rank,
            content,
        });
        let content = Content::Byte(byte);
        self.nodes.push(Node {
            weight: 1,
            parent: Some(branch),
            rank: rank + 1,
            content,
        });
        self.ranking.pop();
        self.ranking.extend([branch, leaf, ESCAPE]);
        self.replace_child(parent, ESCAPE, branch);
        let escape = self.node_mut(ESCAPE);
        escape.parent = Some(branch);
        escape.rank = rank + 2;
        self.leaves[usize::from(byte)] = Some(leaf);
        parent
    }

    fn exchange_subtrees(&mut self, higher: NodeId, lower: NodeId) {
        let (a, b) = (self.node(higher).parent, self.node(lower).parent);
        if let (true, Some(parent)) = (a == b, a) {
            // Siblings are not exchanged but ordered.
            self.node_mut(parent).content = Content::Branch([higher, lower]);
            return;
        }
        self.replace_child(a, higher, lower);
        self.replace_child(b, lower, higher);
        self.node_mut(higher).parent = b;
        self.node_mut(lower).parent = a;
    }

    /// Without a parent, `old` is the root.
    fn replace_child(&mut self, parent: Option<NodeId>, old: NodeId, new: NodeId) {
        let Some(parent) = parent else {
            self.root = new;
            return;
        };
        if let Content::Branch(children) = &mut self.node_mut(parent).content {
            children[usize::from(children[1] == old)] = new;
        }
    }

    fn exchange_ranks(&mut self, a: NodeId, b: NodeId) {
        let (rank_a, rank_b) = (self.node(a).rank, self.node(b).rank);
        self.ranking.swap(rank_a, rank_b);
        self.node_mut(a).rank = rank_b;
        self.node_mut(b).rank = rank_a;
    }

    fn node(&self, id: NodeId) -> &Node {
        &self.nodes[usize::from(id)]
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[usize::from(id)]
    }
}
