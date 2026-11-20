// SPDX-License-Identifier: Apache-2.0
//
// Files embedded into the gnumonic binary so that it can be distributed as a
// single file: the prebuilt preload library, and the plugin source that is
// compiled per target GCC because plugins are tied to the exact GCC build.

/// libgnumonic-preload.so, built by build.rs.
pub const PRELOAD_SO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libgnumonic-preload.so"));

/// Plugin source files as (relative path, contents).
pub const PLUGIN_SOURCES: &[(&str, &str)] = &[
    (
        "gnumonic-plugin.cc",
        include_str!("../../plugin/gnumonic-plugin.cc"),
    ),
    ("json-writer.h", include_str!("../../plugin/json-writer.h")),
];
