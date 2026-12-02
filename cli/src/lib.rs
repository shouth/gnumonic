// SPDX-License-Identifier: Apache-2.0
//
// gnumonic library: everything except argument parsing, so that integration
// tests can use the same code as the CLI.

pub mod cache;
pub mod checks;
pub mod compiler;
pub mod copies;
pub mod db;
pub mod dirs;
pub mod doctor;
pub mod functions;
pub mod html;
pub mod include_graph;
pub mod invocation;
pub mod pass_tree;
pub mod paths;
pub mod pch;
pub mod plugin_cache;
pub mod preload;
pub mod progress;
pub mod records;
pub mod report;
pub mod requests;
pub mod run;
pub mod scope;
pub mod serve;
pub mod setup;
pub mod sources;
pub mod summary;
