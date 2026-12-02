// SPDX-License-Identifier: Apache-2.0
//
// How a unit's front end is divided, for what its samples tell: the front
// end's time that the samples taken in it are scaled to, and what is left of
// it outside of preprocessing and function bodies, which samples taken
// outside of bodies divide (see db::ingest).

use crate::invocation::{Invocation, Phase};

/// From the CPU time of a unit's samples to the time measured of its front end.
pub fn scale(r: &Invocation) -> f64 {
    let Some(req) = &r.requests else { return 0.0 };
    let sampled = req.lexing_ns + req.lost_ns + req.nodes.iter().map(|n| n.2).sum::<u64>();
    let of = |times: [(Phase, u64); 8]| {
        let found = times.iter().find(|(p, _)| *p == Phase::Frontend);
        found.map_or(0, |t| t.1)
    };
    let front = of(r.phases()).saturating_sub(of(r.gc_by_phase()) + of(r.own_by_phase()));
    match sampled {
        0 => 0.0,
        _ => front as f64 / sampled as f64,
    }
}

/// What is left of a unit's front end: without preprocessing, function bodies,
/// garbage collection and gnumonic's own time.
pub fn rest_ns(r: &Invocation) -> u64 {
    let of = |times: [(Phase, u64); 8]| {
        let found = times.iter().find(|(p, _)| *p == Phase::Frontend);
        found.map_or(0, |t| t.1)
    };
    let preprocessing: u64 = r
        .includes
        .iter()
        .flat_map(|i| &i.nodes)
        .filter(|n| n.1 < 0)
        .map(|n| n.2)
        .sum();
    let bodies: u64 = r
        .functions
        .iter()
        .filter_map(|f| f.body)
        .map(|b| b.self_ns)
        .sum();
    let known = of(r.gc_by_phase()) + of(r.own_by_phase()) + preprocessing + bodies;
    of(r.phases()).saturating_sub(known)
}
