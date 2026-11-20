// SPDX-License-Identifier: Apache-2.0
//
// gnumonic GCC plugin. This source is embedded into the gnumonic CLI and built
// on the user's machine against each target GCC's plugin headers
// (`gnumonic setup`).

#include <gcc-plugin.h>

#include <diagnostic-core.h>
#include <plugin-version.h>

int plugin_is_GPL_compatible;

int plugin_init(plugin_name_args *args, plugin_gcc_version *version)
{
  if (!plugin_default_version_check(version, &gcc_version)) {
    error("plugin %qs is built for a different version of GCC", args->base_name);
    return 1;
  }
  return 0;
}
