// SPDX-License-Identifier: Apache-2.0
//
// Trees in tables: each node with its depth and its place in a depth-first
// walk (pre, and post: the last pre below it), so that what is below a node
// is `pre between node.pre and node.post`; and the closure, a row for each
// node and each node above it, so that sums below a node and ways up are
// joins, not recursion.

/// Of nodes given by their parent (None at the top), in the order they come:
/// children are walked in that order.
pub struct Walk {
    pub depth: Vec<i32>,
    pub pre: Vec<i32>,
    pub post: Vec<i32>,
    /// The top of each node's tree.
    pub root: Vec<usize>,
}

impl Walk {
    pub fn new(parents: &[Option<usize>]) -> Self {
        let n = parents.len();
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut roots = Vec::new();
        for (i, &p) in parents.iter().enumerate() {
            match p.filter(|&p| p < n && p != i) {
                Some(p) => children[p].push(i),
                None => roots.push(i),
            }
        }
        let mut walk = Walk {
            depth: vec![0; n],
            pre: vec![-1; n],
            post: vec![-1; n],
            root: (0..n).collect(),
        };
        let mut counter = 0;
        // (node, whether its children are done)
        let mut stack: Vec<(usize, bool)> = roots.iter().rev().map(|&r| (r, false)).collect();
        while let Some((i, done)) = stack.pop() {
            if done {
                walk.post[i] = counter - 1;
                continue;
            }
            if walk.pre[i] >= 0 {
                continue;
            }
            walk.pre[i] = counter;
            counter += 1;
            if let Some(p) = parents[i].filter(|&p| p < n && p != i) {
                walk.depth[i] = walk.depth[p] + 1;
                walk.root[i] = walk.root[p];
            }
            stack.push((i, true));
            stack.extend(children[i].iter().rev().map(|&c| (c, false)));
        }
        // Nodes on a cycle of parents are not reached; they stand alone.
        for i in 0..n {
            if walk.pre[i] < 0 {
                walk.pre[i] = counter;
                walk.post[i] = counter;
                counter += 1;
            }
        }
        walk
    }

    /// Each node with the nodes above it and itself: (ancestor, node, distance).
    pub fn closure(&self, parents: &[Option<usize>], mut each: impl FnMut(usize, usize, i32)) {
        for (i, &depth) in self.depth.iter().enumerate() {
            let mut at = i;
            let mut distance = 0;
            loop {
                each(at, i, distance);
                match parents[at] {
                    Some(p) if distance < depth => {
                        at = p;
                        distance += 1;
                    }
                    _ => break,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_and_closure() {
        //   0        3
        //  / \
        // 1   2
        //     |
        //     4
        let parents = [None, Some(0), Some(0), None, Some(2)];
        let walk = Walk::new(&parents);
        assert_eq!(walk.pre, [0, 1, 2, 4, 3]);
        assert_eq!(walk.post, [3, 1, 3, 4, 3]);
        assert_eq!(walk.depth, [0, 1, 1, 0, 2]);
        assert_eq!(walk.root, [0, 0, 0, 3, 0]);
        let mut rows = Vec::new();
        walk.closure(&parents, |a, n, d| rows.push((a, n, d)));
        assert!(
            rows.contains(&(0, 4, 2)) && rows.contains(&(2, 4, 1)) && rows.contains(&(4, 4, 0))
        );
        assert_eq!(rows.len(), 5 + 4);
    }
}
