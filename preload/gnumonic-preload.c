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
// Configuration (set by the gnumonic CLI):
//   GNUMONIC_SESSION      session directory passed to the plugin
//   GNUMONIC_PLUGIN_MAP   lines "<st_dev>:<st_ino>:<plugin path>", one per
//                         compiler proper; matched by file identity so that
//                         any spelling of the path (symlinks, "bin/../") works
//   GNUMONIC_PLUGIN_ARGS  optional space-separated plugin arguments, e.g.
//                         "timevars=1", passed as -fplugin-arg-gnumonic-<arg>
//
// Constraints:
//   - Code on the exec path may run in a vfork child: no malloc, no stdio.
//     The new argv is built in variable-length arrays on the stack, and the
//     real functions are resolved in a constructor.
//   - Keep the stack small for execs that are not compilers: the decision is
//     made first and only an injected exec allocates anything.
//   - Fail open: on any limit or error, exec the original argv.

#define _GNU_SOURCE

#include <dlfcn.h>
#include <errno.h>
#include <spawn.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define EXPORT __attribute__((visibility("default")))

EXPORT const char gnumonic_preload_version[] = "0.1.0";

extern char **environ;

typedef int (*execve_fn)(const char *, char *const[], char *const[]);
typedef int (*fexecve_fn)(int, char *const[], char *const[]);
typedef int (*spawn_fn)(pid_t *, const char *, const posix_spawn_file_actions_t *, const posix_spawnattr_t *,
  char *const[], char *const[]);

static execve_fn real_execve;
static execve_fn real_execvpe;
static fexecve_fn real_fexecve;
static spawn_fn real_posix_spawn;
static spawn_fn real_posix_spawnp;

static void resolve_real(void)
{
  real_execve = (execve_fn) dlsym(RTLD_NEXT, "execve");
  real_execvpe = (execve_fn) dlsym(RTLD_NEXT, "execvpe");
  real_fexecve = (fexecve_fn) dlsym(RTLD_NEXT, "fexecve");
  real_posix_spawn = (spawn_fn) dlsym(RTLD_NEXT, "posix_spawn");
  real_posix_spawnp = (spawn_fn) dlsym(RTLD_NEXT, "posix_spawnp");
}

__attribute__((constructor)) static void init(void)
{
  resolve_real();
}

// In case another library's constructor execs before ours ran.
static void ensure_real(void)
{
  if (!real_execve) {
    resolve_real();
  }
}

// ---------------------------------------------------------------------------
// Decision

// Generous sanity limits; beyond them the exec passes through unchanged.
#define MAX_ARGS 65536
#define MAX_EXTRA 16

struct plan
{
  size_t argc;
  const char *session;
  const char *plugin;
  size_t plugin_len;
  const char *extra; // GNUMONIC_PLUGIN_ARGS
  size_t extra_count;
  size_t buf_size;
};

static const char *base_name(const char *path)
{
  const char *slash = strrchr(path, '/');
  return slash ? slash + 1 : path;
}

static int is_compiler_proper(const char *name)
{
  return strcmp(name, "cc1") == 0 || strcmp(name, "cc1plus") == 0 || strcmp(name, "lto1") == 0;
}

static int parse_u64(const char **p, uint64_t *out)
{
  const char *s = *p;
  uint64_t v = 0;
  if (*s < '0' || *s > '9') {
    return 0;
  }
  while (*s >= '0' && *s <= '9') {
    v = v * 10 + (uint64_t) (*s - '0');
    ++s;
  }
  *p = s;
  *out = v;
  return 1;
}

// Find the plugin for a file identity in GNUMONIC_PLUGIN_MAP. The result
// points into the environment.
static const char *lookup_plugin(dev_t dev, ino_t ino, size_t *len)
{
  const char *map = getenv("GNUMONIC_PLUGIN_MAP");
  if (!map) {
    return NULL;
  }
  const char *line = map;
  while (*line) {
    const char *end = strchr(line, '\n');
    if (!end) {
      end = line + strlen(line);
    }
    const char *p = line;
    uint64_t d, i;
    if (parse_u64(&p, &d) && *p == ':') {
      ++p;
      if (parse_u64(&p, &i) && *p == ':') {
        ++p;
        if ((dev_t) d == dev && (ino_t) i == ino && p < end) {
          *len = (size_t) (end - p);
          return p;
        }
      }
    }
    line = *end ? end + 1 : end;
  }
  return NULL;
}

static const char k_plugin_prefix[] = "-fplugin=";
static const char k_out_prefix[] = "-fplugin-arg-gnumonic-out=";
static const char k_arg_prefix[] = "-fplugin-arg-gnumonic-";

// Decide whether to inject. `path` is the file to execute, or NULL for an
// fd-based exec. Cheap checks first: most execs in a build are not compilers.
static int make_plan(const char *path, int fd, char *const argv[], struct plan *plan)
{
  const char *session = getenv("GNUMONIC_SESSION");
  if (!session || !*session || !argv || !argv[0]) {
    return 0;
  }
  if (!is_compiler_proper(base_name(path ? path : argv[0]))) {
    return 0;
  }

  size_t argc = 0;
  for (; argv[argc]; ++argc) {
    if (argc >= MAX_ARGS) {
      return 0;
    }
    // Preprocessing only (e.g. ccache, -save-temps): nothing to measure.
    if (strcmp(argv[argc], "-E") == 0) {
      return 0;
    }
  }

  struct stat st;
  if ((path ? stat(path, &st) : fstat(fd, &st)) != 0) {
    return 0;
  }
  size_t plugin_len = 0;
  const char *plugin = lookup_plugin(st.st_dev, st.st_ino, &plugin_len);
  if (!plugin) {
    return 0;
  }

  size_t buf = sizeof k_plugin_prefix + plugin_len + sizeof k_out_prefix + strlen(session);
  size_t extra_count = 0;
  const char *extra = getenv("GNUMONIC_PLUGIN_ARGS");
  for (const char *e = extra; e && *e;) {
    size_t len = strcspn(e, " ");
    if (len > 0) {
      if (++extra_count > MAX_EXTRA) {
        return 0;
      }
      buf += sizeof k_arg_prefix + len;
    }
    e += len;
    while (*e == ' ') {
      ++e;
    }
  }

  plan->argc = argc;
  plan->session = session;
  plan->plugin = plugin;
  plan->plugin_len = plugin_len;
  plan->extra = extra;
  plan->extra_count = extra_count;
  plan->buf_size = buf;
  return 1;
}

static char *put(char **cursor, const char *prefix, size_t prefix_len, const char *value, size_t len)
{
  char *s = *cursor;
  memcpy(s, prefix, prefix_len);
  memcpy(s + prefix_len, value, len);
  s[prefix_len + len] = '\0';
  *cursor = s + prefix_len + len + 1;
  return s;
}

// Fill `out` (plan->argc + 2 + plan->extra_count + 1 entries) using `buf`
// (plan->buf_size bytes).
static void build_argv(const struct plan *plan, char *const argv[], char **out, char *buf)
{
  size_t n = 0;
  for (size_t i = 0; i < plan->argc; ++i) {
    out[n++] = argv[i];
  }
  char *cursor = buf;
  out[n++] = put(&cursor, k_plugin_prefix, sizeof k_plugin_prefix - 1, plan->plugin, plan->plugin_len);
  out[n++] = put(&cursor, k_out_prefix, sizeof k_out_prefix - 1, plan->session, strlen(plan->session));
  for (const char *e = plan->extra; e && *e;) {
    size_t len = strcspn(e, " ");
    if (len > 0) {
      out[n++] = put(&cursor, k_arg_prefix, sizeof k_arg_prefix - 1, e, len);
    }
    e += len;
    while (*e == ' ') {
      ++e;
    }
  }
  out[n] = NULL;
}

// Declares `name` as the argv to use: the injected one if `plan_ok`, else the
// original. The arrays live in the caller's frame (needed across the exec).
#define INJECTED_ARGV(name, plan, plan_ok, argv)                              \
  char *name##_storage[(plan_ok) ? (plan).argc + 3 + (plan).extra_count : 1]; \
  char name##_buf[(plan_ok) ? (plan).buf_size : 1];                           \
  if (plan_ok) {                                                              \
    build_argv(&(plan), (argv), name##_storage, name##_buf);                  \
  }                                                                           \
  char *const *name = (plan_ok) ? name##_storage : (argv)

// For the PATH-searching variants: compilers are always run by absolute or
// relative path, so a bare name is never a compiler proper we know.
static const char *searched_path(const char *file)
{
  return file && strchr(file, '/') ? file : NULL;
}

// ---------------------------------------------------------------------------
// exec family

EXPORT int execve(const char *path, char *const argv[], char *const envp[])
{
  ensure_real();
  struct plan plan = { 0 };
  int ok = make_plan(path, -1, argv, &plan);
  INJECTED_ARGV(args, plan, ok, argv);
  return real_execve(path, args, envp);
}

EXPORT int execv(const char *path, char *const argv[])
{
  return execve(path, argv, environ);
}

EXPORT int execvpe(const char *file, char *const argv[], char *const envp[])
{
  ensure_real();
  const char *path = searched_path(file);
  struct plan plan = { 0 };
  int ok = path && make_plan(path, -1, argv, &plan);
  INJECTED_ARGV(args, plan, ok, argv);
  return real_execvpe(file, args, envp);
}

EXPORT int execvp(const char *file, char *const argv[])
{
  return execvpe(file, argv, environ);
}

EXPORT int fexecve(int fd, char *const argv[], char *const envp[])
{
  ensure_real();
  struct plan plan = { 0 };
  int ok = make_plan(NULL, fd, argv, &plan);
  INJECTED_ARGV(args, plan, ok, argv);
  return real_fexecve(fd, args, envp);
}

// The variadic forms: count the arguments, then collect them into a
// variable-length array.
static size_t count_args(va_list ap)
{
  size_t n = 1;
  while (va_arg(ap, char *) != NULL) {
    ++n;
  }
  return n;
}

// `n` counts `first`, which glibc declares non-null.
static void collect_args(const char *first, va_list ap, char **out, size_t n)
{
  out[0] = (char *) first;
  for (size_t i = 1; i < n; ++i) {
    out[i] = va_arg(ap, char *);
  }
  out[n] = NULL;
}

EXPORT int execl(const char *path, const char *arg, ...)
{
  va_list ap, count;
  va_start(ap, arg);
  va_copy(count, ap);
  size_t n = count_args(count);
  va_end(count);
  if (n > MAX_ARGS) {
    va_end(ap);
    errno = E2BIG;
    return -1;
  }
  char *args[n + 1];
  collect_args(arg, ap, args, n);
  va_end(ap);
  return execve(path, args, environ);
}

EXPORT int execlp(const char *file, const char *arg, ...)
{
  va_list ap, count;
  va_start(ap, arg);
  va_copy(count, ap);
  size_t n = count_args(count);
  va_end(count);
  if (n > MAX_ARGS) {
    va_end(ap);
    errno = E2BIG;
    return -1;
  }
  char *args[n + 1];
  collect_args(arg, ap, args, n);
  va_end(ap);
  return execvpe(file, args, environ);
}

EXPORT int execle(const char *path, const char *arg, ...)
{
  va_list ap, count;
  va_start(ap, arg);
  va_copy(count, ap);
  size_t n = count_args(count);
  va_end(count);
  if (n > MAX_ARGS) {
    va_end(ap);
    errno = E2BIG;
    return -1;
  }
  char *args[n + 1];
  collect_args(arg, ap, args, n);
  (void) va_arg(ap, char *); // the terminating NULL
  char *const *envp = va_arg(ap, char *const *);
  va_end(ap);
  return execve(path, args, envp);
}

// ---------------------------------------------------------------------------
// posix_spawn family

EXPORT int posix_spawn(pid_t *pid, const char *path, const posix_spawn_file_actions_t *actions,
  const posix_spawnattr_t *attr, char *const argv[], char *const envp[])
{
  ensure_real();
  struct plan plan = { 0 };
  int ok = make_plan(path, -1, argv, &plan);
  INJECTED_ARGV(args, plan, ok, argv);
  return real_posix_spawn(pid, path, actions, attr, args, envp);
}

EXPORT int posix_spawnp(pid_t *pid, const char *file, const posix_spawn_file_actions_t *actions,
  const posix_spawnattr_t *attr, char *const argv[], char *const envp[])
{
  ensure_real();
  const char *path = searched_path(file);
  struct plan plan = { 0 };
  int ok = path && make_plan(path, -1, argv, &plan);
  INJECTED_ARGV(args, plan, ok, argv);
  return real_posix_spawnp(pid, file, actions, attr, args, envp);
}
