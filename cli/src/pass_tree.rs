// SPDX-License-Identifier: Apache-2.0
//
// GCC's pass pipeline: the names of its lists of passes, at the top of the
// tree of passes (db::ingest's pass_nodes).

/// GCC's names of its top-level pass lists.
pub fn list_name(list: &str) -> &str {
    match list {
        "lowering" => "all_lowering_passes",
        "small_ipa" => "all_small_ipa_passes",
        "regular_ipa" => "all_regular_ipa_passes",
        "late_ipa" => "all_late_ipa_passes",
        "rest" => "all_passes",
        other => other,
    }
}
