// SPDX-License-Identifier: Apache-2.0
//
// gnumonic library: everything except argument parsing, so that integration
// tests can use the same code as the CLI.

pub mod body_tree;
pub mod causes;
pub mod compiler;
pub mod dirs;
pub mod doctor;
pub mod embedded;
pub mod export;
pub mod functions;
pub mod html;
pub mod include_cost;
pub mod include_graph;
pub mod include_reach;
pub mod invocation;
pub mod limits;
pub mod pass_tree;
pub mod plugin_cache;
pub mod report;
pub mod run;
pub mod setup;
pub mod store;
pub mod summary;
pub mod view;
