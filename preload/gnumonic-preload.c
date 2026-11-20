// SPDX-License-Identifier: Apache-2.0
//
// libgnumonic-preload.so: injected into the wrapped build via LD_PRELOAD.
//
// Responsibility: intercept exec / posix_spawn calls, and when the target is a
// GCC compiler proper (cc1, cc1plus, lto1) for which a matching gnumonic plugin
// has been built, append
//   -fplugin=<plugin.so> -fplugin-arg-gnumonic-out=<session dir>
// to its argv. Every other exec passes through unchanged.
//
// Constraints:
//   - Code on the exec path may run in a vfork child: no malloc, no stdio.
//   - Fail open: on any internal error, exec the original argv unchanged.

#define _GNU_SOURCE

__attribute__((visibility("default"))) const char gnumonic_preload_version[] = "0.1.0";
