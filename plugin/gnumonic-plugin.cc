// SPDX-License-Identifier: Apache-2.0
//
// gnumonic GCC plugin. This source is embedded into the gnumonic CLI and built
// on the user's machine against each target GCC's plugin headers
// (`gnumonic setup`).
//
// For each compiler process it records, and writes as one JSON file at
// PLUGIN_FINISH:
//   - process information and resource usage (CPU time, peak RSS)
//   - GCC's own timevar report (the data behind -ftime-report)
//   - per optimization pass instance (with the instance it is nested in):
//     execution count, inclusive and self wall time
//   - every function whose body the front end processed or that was
//     optimized: names, definition site, linkage, the front end's time in its
//     body, and the self time of each optimization pass run on it
//   - the include tree of C-family translation units, and every #include
//     directive (also those an include guard skips)
//   - garbage collection: every collection's start and duration, and per pass
//     instance the time collected while it was the innermost pass; it is
//     excluded from pass and function times (GCC collects between passes)
//   - the plugin's own time, by the phase it was spent in and what it was for;
//     it is excluded from pass, function and include times
//   - timestamps of compilation milestones, from which the CLI derives a
//     coarse phase breakdown that is available with every GCC version
//
// The plugin never changes code generation and prints nothing, but for a line
// on stderr when the record cannot be written. Measurement failures only lose
// data; they do not fail the compilation.
//
// Written in C++11: `gnumonic setup` compiles it in the dialect the target GCC
// requires for its own build (C++11 up to GCC 14, C++14 from GCC 15), the only
// mode its plugin headers are guaranteed to support.

// Standard headers must come before the GCC headers, which poison or redefine
// several libc identifiers.
#include <algorithm>
#include <cerrno>
#include <cinttypes>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <iterator>
#include <memory>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#include <fcntl.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <unistd.h>

#include <gcc-plugin.h>

#include <context.h>
#include <coretypes.h>
#include <function.h>
#include <input.h>
#include <langhooks.h>
#include <options.h>
#include <opts.h>
#include <pass_manager.h>
#include <plugin-version.h>
#include <target.h>
#include <timevar.h>
#include <toplev.h>
#include <tree-pass.h>
#include <tree.h>

// cp-tree.h must come before diagnostic-core.h.
#include <cp/cp-tree.h>

#include <c-family/c-pragma.h>
#include <cpplib.h>
#include <diagnostic-core.h>
#include <incpath.h>
#include <line-map.h>

// From GCC 15, cp-tree.h makes this a function of the C++ front end.
#undef seen_error

// parse_in only exists in the C-family front ends; lto1 loads the plugin too,
// so the reference must not be required to resolve.
extern cpp_reader *parse_in __attribute__((weak));
// Only in front ends with the C preprocessor. The first finds the file an
// #include names (it is made for header units but does nothing with them), the
// second gives the directories searched for headers.
extern const char *cpp_probe_header_unit(cpp_reader *, const char *file, bool angle_p, location_t)
  __attribute__((weak));
extern struct cpp_dir *get_added_cpp_dirs(incpath_kind) __attribute__((weak));
// Only in the C++ front end (read by processing_template_decl and by
// DECL_CLONED_FUNCTION_P).
extern struct saved_scope *scope_chain __attribute__((weak));
extern tree cp_global_trees[CPTI_MAX] __attribute__((weak));
#if GCCPLUGIN_VERSION_MAJOR >= 14
#include <json.h>
#endif

int plugin_is_GPL_compatible;

namespace {

constexpr const char *kSchema = "gnumonic.invocation/2";
constexpr const char *kMarkerName = "*gnumonic_marker";

std::uint64_t now_ns()
{
  timespec ts;
  clock_gettime(CLOCK_MONOTONIC, &ts);
  return static_cast<std::uint64_t>(ts.tv_sec) * 1000000000u + static_cast<std::uint64_t>(ts.tv_nsec);
}

std::uint64_t timeval_ns(const timeval &tv)
{
  return static_cast<std::uint64_t>(tv.tv_sec) * 1000000000u + static_cast<std::uint64_t>(tv.tv_usec) * 1000u;
}

// ---------------------------------------------------------------------------
// Configuration and global state

struct Config
{
  std::string out_dir;
  bool version_check = true;
  // GCC's timevars cost one or two system calls per timer transition before
  // GCC 15 (times/getrusage), which more than doubles C++ compile times. From
  // GCC 15 they use clock_gettime and are cheap, so enable them by default only
  // there. Overridable with -fplugin-arg-gnumonic-timevars=0|1.
  bool timevars = GCCPLUGIN_VERSION_MAJOR >= 15;
};

// One pass instance of the pipeline (a pass name can occur at several places:
// fre, ccp, dce...), with the instance it is nested in.
struct PassStat
{
  std::string name;
  int type;
  std::string list;
  // Index of the enclosing pass instance, -1 at the top of a list.
  long parent = -1;
  // GCC's static_pass_number of the instance.
  int instance = 0;
  std::uint64_t count = 0;
  std::uint64_t inclusive_ns = 0;
  std::uint64_t self_ns = 0;
  // Garbage collection while this was the innermost pass; excluded from its
  // self time (and from every pass's).
  std::uint64_t gc_ns = 0;
};

// What a function body the front end processed is; see classify_body().
enum class BodyKind
{
  Instance,
  Template,
  Source,
  Other
};

// The front end's time in a function's body.
struct Body
{
  BodyKind kind;
  // A constructor or destructor variant GCC made from another one.
  bool clone;
  std::uint64_t inclusive_ns;
  // Without the bodies processed while this one was, and garbage collection.
  std::uint64_t self_ns;
};

struct FunctionStat
{
  std::string name;
  // Assembler (mangled) name; identifies the same function across units.
  // Empty when GCC had not assigned it (reading it would mangle the name).
  std::string asm_name;
  std::string file;
  int line = 0;
  // Linkage, for telling functions that every user compiles (inline
  // functions, template instances) from functions defined once.
  bool comdat = false;
  bool is_public = false;
  bool declared_inline = false;
  // Self time of optimization passes run on this function.
  std::uint64_t passes_ns = 0;
  // The same by pass (index into pass_stats), in the order first run; a
  // function runs some tens of passes, so a linear search is cheap.
  std::vector<std::pair<std::size_t, std::uint64_t>> by_pass;
  bool has_body = false;
  Body body {};
};

struct Frame
{
  const opt_pass *pass;
  std::size_t stat;
  function *fn;
  std::uint64_t start;
  std::uint64_t children_ns;
};

struct BodyFrame
{
  unsigned uid;
  BodyKind kind;
  std::uint64_t start;
  // What is not this body's own time.
  std::uint64_t children_ns;
};

Config config;
std::uint64_t init_ns;
bool timer_owned;
const plugin_gcc_version *gcc_ver;

// Every pass instance of the static pipeline, in pipeline order, and any other
// pass that runs, as it first runs.
std::vector<PassStat> pass_stats;
std::unordered_map<const opt_pass *, std::size_t> pass_index_by_ptr;

std::vector<Frame> pass_stack;
std::unordered_map<unsigned, FunctionStat> function_stats;

std::uint64_t markers_without_pass;

std::uint64_t gc_ns;
std::uint64_t gc_count;
std::uint64_t gc_start;
// Every collection: (start, duration).
std::vector<std::pair<std::uint64_t, std::uint64_t>> gc_events;

// Milestones (0 = not reached). See the "phase_marks" output.
struct Marks
{
  std::uint64_t start_unit = 0;
  std::uint64_t first_pass = 0;
  std::uint64_t ipa_start = 0;
  std::uint64_t ipa_end = 0;
  std::uint64_t first_all_passes = 0;
  std::uint64_t last_all_passes_end = 0;
  std::uint64_t finish_unit = 0;
};
Marks marks;

void set_once(std::uint64_t &mark, std::uint64_t t)
{
  if (!mark) {
    mark = t;
  }
}
std::uint64_t stale_pass_frames;

// ---------------------------------------------------------------------------
// The plugin's own time
//
// The time of passes, function bodies and includes is taken from a clock that
// stands still while the plugin works, so that none of it is in them. What the
// plugin makes the compiler do (looking up a name can instantiate a template)
// is its own time too. Not in it: loading the plugin, running the marker
// passes, and effects on caches and the like.

enum class Hook
{
  PassStart,
  PassEnd,
  BodyStart,
  BodyEnd,
  ParseStart,
  Include,
  FileChange,
  DirectiveFiles
};
const char *const kHooks[] = { "pass_start", "pass_end", "body_start", "body_end", "parse_start", "include",
  "file_change", "directive_files" };
constexpr std::size_t kHookCount = sizeof kHooks / sizeof *kHooks;

struct HookStat
{
  std::uint64_t count = 0;
  std::uint64_t ns = 0;
};
HookStat hook_stats[kHookCount];
// By phase, as the CLI derives them from the milestones; what comes after the
// last function counts as compiling functions.
constexpr std::size_t kPhaseCount = 8;
std::uint64_t own_phase_ns[kPhaseCount];
std::uint64_t own_ns;
// Garbage collection while the plugin works; it is listed with the others.
std::uint64_t own_gc_ns;
int own_depth;
std::uint64_t own_start;

std::size_t current_phase()
{
  if (marks.finish_unit) {
    return 7;
  }
  if (marks.first_all_passes) {
    return 5;
  }
  if (marks.ipa_end) {
    return 4;
  }
  if (marks.ipa_start) {
    return 3;
  }
  if (marks.first_pass) {
    return 2;
  }
  return marks.start_unit ? 1 : 0;
}

// The plugin works while one exists. Nested ones are part of the outer one.
class OwnTime
{
public:
  explicit OwnTime(Hook hook)
    : m_hook(hook)
  {
    if (own_depth++ == 0) {
      own_start = now_ns();
    }
  }
  OwnTime(const OwnTime &) = delete;
  OwnTime &operator=(const OwnTime &) = delete;
  ~OwnTime()
  {
    if (--own_depth > 0) {
      return;
    }
    std::uint64_t ns = now_ns() - own_start - own_gc_ns;
    own_gc_ns = 0;
    HookStat &stat = hook_stats[static_cast<std::size_t>(m_hook)];
    ++stat.count;
    stat.ns += ns;
    own_phase_ns[current_phase()] += ns;
    own_ns += ns;
  }
  // When the plugin started to work.
  std::uint64_t started() const { return own_start; }
  // The same on the clock without the plugin's work.
  std::uint64_t compiler_time() const { return own_start - own_ns; }

private:
  Hook m_hook;
};

// ---------------------------------------------------------------------------
// Marker passes
//
// GCC (before 16) has no "pass finished" event. A marker pass is inserted
// directly after every pass; GCC evaluates the marker's gate right after the
// preceding pass (and its sub-passes) returned, which PLUGIN_OVERRIDE_GATE lets
// us observe. Markers always gate to false, so they never execute.
//
// IPA_PASS markers must be ipa_opt_pass_d: passes.cc casts every IPA_PASS to
// ipa_opt_pass_d and reads its summary hooks before evaluating the gate.

pass_data marker_data(opt_pass_type type)
{
  pass_data data {};
  data.type = type;
  data.name = kMarkerName;
  data.optinfo_flags = OPTGROUP_NONE;
  data.tv_id = TV_NONE;
  return data;
}

class MarkerPass final : public opt_pass
{
public:
  const char *target;

  MarkerPass(opt_pass_type type, const char *target)
    : opt_pass(marker_data(type), g)
    , target(target)
  {
  }

  opt_pass *clone() final override { return new MarkerPass(type, target); }
  bool gate(function *) final override { return false; }
};

class IpaMarkerPass final : public ipa_opt_pass_d
{
public:
  const char *target;

  explicit IpaMarkerPass(const char *target)
    : ipa_opt_pass_d(marker_data(IPA_PASS), g, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr, 0, nullptr,
        nullptr)
    , target(target)
  {
  }

  opt_pass *clone() final override { return new IpaMarkerPass(target); }
  bool gate(function *) final override { return false; }
};

const char *marker_target(const opt_pass *pass)
{
  if (!pass || pass->name != kMarkerName) {
    return nullptr;
  }
  if (pass->type == IPA_PASS) {
    return static_cast<const IpaMarkerPass *>(pass)->target;
  }
  return static_cast<const MarkerPass *>(pass)->target;
}

std::size_t add_pass_stat(const opt_pass *pass, const char *list, long parent)
{
  std::size_t index = pass_stats.size();
  PassStat stat;
  stat.name = pass->name ? pass->name : "<unnamed>";
  stat.type = pass->type;
  stat.list = list;
  stat.parent = parent;
  stat.instance = pass->static_pass_number;
  pass_stats.push_back(std::move(stat));
  pass_index_by_ptr.emplace(pass, index);
  return index;
}

// Walks a pass list and the lists nested in its passes, giving every instance
// its stats entry and its enclosing instance.
void collect_passes(opt_pass *pass, const char *list, long parent, std::vector<opt_pass *> &out)
{
  for (; pass; pass = pass->next) {
    out.push_back(pass);
    std::size_t index = add_pass_stat(pass, list, parent);
    collect_passes(pass->sub, list, static_cast<long>(index), out);
  }
}

void register_markers()
{
  std::vector<opt_pass *> passes;
  gcc::pass_manager *pm = g->get_passes();
  collect_passes(pm->all_lowering_passes, "lowering", -1, passes);
  collect_passes(pm->all_small_ipa_passes, "small_ipa", -1, passes);
  collect_passes(pm->all_regular_ipa_passes, "regular_ipa", -1, passes);
  collect_passes(pm->all_late_ipa_passes, "late_ipa", -1, passes);
  collect_passes(pm->all_passes, "rest", -1, passes);

  // register_pass with instance 0 inserts after every instance of the named
  // pass, so register once per distinct (type, name).
  std::vector<std::pair<int, std::string>> done;
  for (opt_pass *pass : passes) {
    if (!pass->name) {
      continue;
    }
    std::pair<int, std::string> key(pass->type, pass->name);
    if (std::find(done.begin(), done.end(), key) != done.end()) {
      continue;
    }
    done.push_back(key);

    opt_pass *marker;
    if (pass->type == IPA_PASS) {
      marker = new IpaMarkerPass(pass->name);
    } else {
      marker = new MarkerPass(pass->type, pass->name);
    }
    register_pass(marker, PASS_POS_INSERT_AFTER, pass->name, 0);
  }
}

// ---------------------------------------------------------------------------
// Function statistics

FunctionStat &function_stat(tree decl)
{
  unsigned uid = DECL_UID(decl);
  auto it = function_stats.find(uid);
  if (it != function_stats.end()) {
    return it->second;
  }
  // Resolve the name now, while the decl is certainly alive; trees are
  // garbage collected and must not be dereferenced later.
  FunctionStat stat;
  // An IPA clone (".isra", ".constprop", ...) has a name of its own that
  // lacks the template arguments; take the name of the function it was
  // cloned from, and keep the clone's suffix.
  tree origin = DECL_ORIGIN(decl);
  const char *name = lang_hooks.decl_printable_name(origin, 1);
  stat.name = name ? name : "<anonymous>";
  if (origin != decl && DECL_NAME(decl)) {
    const char *suffix = strchr(IDENTIFIER_POINTER(DECL_NAME(decl)), '.');
    if (suffix && stat.name.find('.') == std::string::npos) {
      stat.name += suffix;
    }
  }
  expanded_location loc = expand_location(DECL_SOURCE_LOCATION(decl));
  if (loc.file) {
    stat.file = loc.file;
    stat.line = loc.line;
  }
  return function_stats.emplace(uid, std::move(stat)).first->second;
}

// Linkage and the assembler name are settled once the function is in the
// symbol table, i.e. by the time passes run on it. The linkage is that of
// the function in the source: an IPA clone is always local, but it is the
// same function as the one it was cloned from, as far as other units go.
void update_linkage(FunctionStat &stat, tree decl)
{
  if (stat.asm_name.empty() && DECL_ASSEMBLER_NAME_SET_P(decl)) {
    stat.asm_name = IDENTIFIER_POINTER(DECL_ASSEMBLER_NAME_RAW(decl));
  }
  tree origin = DECL_ORIGIN(decl);
  stat.comdat = DECL_COMDAT(origin);
  stat.is_public = TREE_PUBLIC(origin);
  stat.declared_inline = DECL_DECLARED_INLINE_P(origin);
}

// ---------------------------------------------------------------------------
// Include tree
//
// LC_ENTER / LC_LEAVE line map changes from the preprocessor. In C++ the
// whole unit is lexed before parsing, so the time inside a header is its
// preprocessing and lexing time only, not the cost of parsing it.

struct IncludeNode
{
  std::size_t file;
  int parent;
  std::uint64_t enter;
  std::uint64_t leave;
};

std::vector<std::string> include_files;
std::unordered_map<std::string, std::size_t> include_file_index;
std::vector<IncludeNode> include_nodes;
std::vector<int> include_stack;
void (*previous_file_change)(cpp_reader *, const line_map_ordinary *);

// The index of a file in include_files, where it is added if new.
std::size_t include_file(const std::string &path)
{
  auto inserted = include_file_index.emplace(path, include_files.size());
  if (inserted.second) {
    include_files.push_back(path);
  }
  return inserted.first->second;
}

// Every #include directive, also those that read nothing (a file already read
// under an include guard or #pragma once): the node it is in (-1: the main
// file), the name as written, the node it entered (-1 if none), and the file
// it names.
struct IncludeDirective
{
  int includer;
  // "include", "include_next" or "import": they search from different places.
  std::string directive;
  std::string name;
  bool angle;
  int line;
  int target;
  // Index into include_files, -1 if not known.
  long file;
};
std::vector<IncludeDirective> include_directives;
long pending_directive = -1;
void (*previous_include)(cpp_reader *, location_t, const unsigned char *, const char *, int, const cpp_token **);

void on_include(cpp_reader *reader, location_t loc, const unsigned char *directive, const char *name, int angle,
  const cpp_token **comments)
{
  {
    OwnTime own(Hook::Include);
    int includer = include_stack.empty() ? -1 : include_stack.back();
    const char *kind = directive ? reinterpret_cast<const char *>(directive) : "";
    pending_directive = static_cast<long>(include_directives.size());
    include_directives.push_back(
      IncludeDirective { includer, kind, name ? name : "", angle != 0, expand_location(loc).line, -1, -1 });
  }
  if (previous_include) {
    previous_include(reader, loc, directive, name, angle, comments);
  }
}

void on_file_change(cpp_reader *reader, const line_map_ordinary *map)
{
  if (map && (map->reason == LC_ENTER || map->reason == LC_LEAVE)) {
    OwnTime own(Hook::FileChange);
    if (map->reason == LC_ENTER) {
      std::size_t file = include_file(ORDINARY_MAP_FILE_NAME(map));
      int parent = include_stack.empty() ? -1 : include_stack.back();
      // The file a directive just named, if it is read from where it was.
      if (pending_directive >= 0 && include_directives[pending_directive].includer == parent) {
        include_directives[pending_directive].target = static_cast<int>(include_nodes.size());
      }
      pending_directive = -1;
      include_stack.push_back(static_cast<int>(include_nodes.size()));
      include_nodes.push_back(IncludeNode { file, parent, own.compiler_time(), 0 });
    } else if (map->reason == LC_LEAVE && !include_stack.empty()) {
      pending_directive = -1;
      include_nodes[include_stack.back()].leave = own.compiler_time();
      include_stack.pop_back();
    }
  }
  if (previous_file_change) {
    previous_file_change(reader, map);
  }
}

bool is_file(const std::string &path)
{
  struct stat st;
  return stat(path.c_str(), &st) == 0 && !S_ISDIR(st.st_mode);
}

bool same_file(const std::string &a, const std::string &b)
{
  struct stat sa, sb;
  return a == b
    || (stat(a.c_str(), &sa) == 0 && stat(b.c_str(), &sb) == 0 && sa.st_dev == sb.st_dev && sa.st_ino == sb.st_ino);
}

// The directory of a file as libcpp puts it before a name.
std::string directory_prefix(const std::string &path)
{
  std::size_t slash = path.rfind('/');
  return slash == std::string::npos ? std::string() : path.substr(0, slash + 1);
}

// A file found for a directive, and the directories libcpp would go on to for
// #include_next in it (not known when it was not found in one of them).
struct FoundFile
{
  std::string path;
  bool next_known = false;
  const cpp_dir *next = nullptr;
};

std::string path_in(const cpp_dir *dir, const std::string &name)
{
  std::string path = dir->name;
  if (!path.empty() && path.back() != '/') {
    path += '/';
  }
  return path + name;
}

// Searches for a name in the directories from DIR on, as libcpp does.
FoundFile search_from(const cpp_dir *dir, const std::string &name)
{
  FoundFile found;
  for (; dir && !dir->construct; dir = dir->next) {
    std::string path = path_in(dir, name);
    if (is_file(path)) {
      found.path = path;
      found.next_known = true;
      found.next = dir->next;
      break;
    }
  }
  return found;
}

// Finds the file each directive names, also of those that read nothing, which
// libcpp does not report. Asked for a name, it answers from what it found
// before. That has to wait until everything is preprocessed: it would report a
// missing file itself, less precisely than the directive does (which ends the
// compilation). It is not asked for what depends on the file the directive is
// in; that is searched for in the same way.
void find_directive_files()
{
  if (!&parse_in || !parse_in || !cpp_probe_header_unit || !get_added_cpp_dirs) {
    return;
  }
  const std::string main_prefix = directory_prefix(main_input_filename ? main_input_filename : "");
  // The directories for "...", then those for <...>.
  const cpp_dir *directories = get_added_cpp_dirs(INC_QUOTE);
  // How each node's file was found. A directive comes after the one that read
  // the file it is in.
  std::vector<FoundFile> read(include_nodes.size());
  std::vector<bool> has_next(include_nodes.size());
  for (const IncludeDirective &d : include_directives) {
    if (d.includer >= 0 && d.directive == "include_next") {
      has_next[d.includer] = true;
    }
  }
  for (IncludeDirective &d : include_directives) {
    FoundFile found;
    if (d.name.empty()) {
      continue;
    }
    if (d.name[0] == '/') {
      found.path = d.name;
    } else if (d.directive == "include_next") {
      // In the main file, or one with an absolute name, it is an #include.
      if (d.includer >= 0 && read[d.includer].next_known) {
        found = search_from(read[d.includer].next, d.name);
      }
    } else if (d.angle) {
      const char *path = cpp_probe_header_unit(parse_in, d.name.c_str(), true, UNKNOWN_LOCATION);
      found.path = path ? path : "";
      // For #include_next in it. A directory can be in both parts; this is the
      // one for <...>. The path can be another one than by the directory:
      // libcpp shortens those of system headers.
      for (const cpp_dir *dir = directories; d.target >= 0 && has_next[d.target] && dir; dir = dir->next) {
        if (same_file(path_in(dir, d.name), found.path)) {
          found.next_known = true;
          found.next = dir->next;
        }
      }
    } else {
      // A quoted name is looked for beside the file it is in first.
      std::string beside
        = (d.includer < 0 ? main_prefix : directory_prefix(include_files[include_nodes[d.includer].file])) + d.name;
      if (is_file(beside)) {
        found.path = beside;
        found.next_known = true;
        found.next = directories;
      } else {
        found = search_from(directories, d.name);
      }
    }
    if (!found.path.empty()) {
      d.file = static_cast<long>(include_file(found.path));
    }
    if (d.target >= 0) {
      read[d.target] = found;
    }
  }
}

void hook_preprocessor()
{
  if (&parse_in == nullptr || !parse_in) {
    return;
  }
  cpp_callbacks *callbacks = cpp_get_callbacks(parse_in);
  if (callbacks && callbacks->file_change != on_file_change) {
    previous_file_change = callbacks->file_change;
    callbacks->file_change = on_file_change;
  }
  if (callbacks && callbacks->include != on_include) {
    previous_include = callbacks->include;
    callbacks->include = on_include;
  }
}

// ---------------------------------------------------------------------------
// Pass timing

std::size_t pass_stat_index(const opt_pass *pass)
{
  auto it = pass_index_by_ptr.find(pass);
  if (it != pass_index_by_ptr.end()) {
    return it->second;
  }
  // Not in the static pipeline (added by another plugin, say).
  return add_pass_stat(pass, "other", -1);
}

void close_frame(std::uint64_t t)
{
  Frame frame = pass_stack.back();
  pass_stack.pop_back();
  std::uint64_t inclusive = t - frame.start;
  std::uint64_t self = inclusive > frame.children_ns ? inclusive - frame.children_ns : 0;

  PassStat &stat = pass_stats[frame.stat];
  stat.count += 1;
  stat.inclusive_ns += inclusive;
  stat.self_ns += self;

  if (!pass_stack.empty()) {
    pass_stack.back().children_ns += inclusive;
  }
  if (frame.fn && frame.fn->decl) {
    FunctionStat &stat = function_stat(frame.fn->decl);
    stat.passes_ns += self;
    auto it = std::find_if(stat.by_pass.begin(), stat.by_pass.end(),
      [&frame](const std::pair<std::size_t, std::uint64_t> &e) { return e.first == frame.stat; });
    if (it == stat.by_pass.end()) {
      stat.by_pass.emplace_back(frame.stat, self);
    } else {
      it->second += self;
    }
    update_linkage(stat, frame.fn->decl);
  }
}

// A function's frames can be left open when a pass discards the function body
// (TODO_discard_function returns before the following markers run). They are
// recognisable because the next pass runs on a different function.
void drop_stale_frames(function *fn, std::uint64_t t)
{
  while (!pass_stack.empty() && pass_stack.back().fn && pass_stack.back().fn != fn) {
    close_frame(t);
    ++stale_pass_frames;
  }
}

void on_pass_execution(void *gcc_data, void *)
{
  OwnTime own(Hook::PassStart);
  auto *pass = static_cast<opt_pass *>(gcc_data);
  std::uint64_t t = own.compiler_time();
  set_once(marks.first_pass, own.started());
  drop_stale_frames(cfun, t);
  pass_stack.push_back(Frame { pass, pass_stat_index(pass), cfun, t, 0 });
}

void on_override_gate(void *, void *)
{
  const char *target = marker_target(current_pass);
  if (!target) {
    return;
  }
  OwnTime own(Hook::PassEnd);
  // The pass before this marker may not have run (gate false or skipped), in
  // which case nothing was pushed and the top frame belongs to an outer pass.
  if (pass_stack.empty() || std::strcmp(pass_stack.back().pass->name, target) != 0) {
    ++markers_without_pass;
    return;
  }
  close_frame(own.compiler_time());
}

// ---------------------------------------------------------------------------
// Front end: function bodies
//
// PLUGIN_FINISH_PARSE_FUNCTION marks the end of every body the C and C++ front
// ends process, but PLUGIN_START_PARSE_FUNCTION the start only of some: not of
// template instances or of functions defined in a class. Every body starts with
// allocate_struct_function, though, which calls the target's
// set_current_function hook, so that hook is wrapped. It also runs on every
// later switch of the current function; only the first call for a function is
// its start.
//
// The time of a body includes what the front end does while in it, like
// instantiating classes it needs. Not in any body: declarations, classes,
// variables, and what comes before and after a body.

std::vector<BodyFrame> body_stack;
std::unordered_set<unsigned> finished_bodies;
// Functions PLUGIN_START_PARSE_FUNCTION was reported for.
std::unordered_set<unsigned> started_by_parser;
bool is_cxx;
void (*previous_set_current_function)(tree);

// Ends without a start; starts given up because an enclosing body ended first,
// and their time, which is not added to any other body. GCC 13 and 14 do not
// report the end of the functions they make of a coroutine, so those are given
// up.
std::uint64_t bodies_unmatched;
std::uint64_t bodies_dropped;
std::uint64_t bodies_dropped_ns;

BodyKind classify_body(tree decl)
{
  if (!is_cxx) {
    return BodyKind::Source;
  }
  if (&scope_chain && scope_chain && processing_template_decl) {
    return BodyKind::Template;
  }
  if (DECL_LANG_SPECIFIC(decl) && DECL_TEMPLATE_INSTANTIATION(decl)) {
    return BodyKind::Instance;
  }
  // What is left are functions defined in a class, lambdas, and functions
  // without a definition in the source (implicit members...).
  return started_by_parser.count(DECL_UID(decl)) ? BodyKind::Source : BodyKind::Other;
}

void on_set_current_function(tree decl)
{
  previous_set_current_function(decl);
  // Passes switch functions too, and the front end is done by then.
  if (!decl || TREE_CODE(decl) != FUNCTION_DECL || marks.first_pass) {
    return;
  }
  OwnTime own(Hook::BodyStart);
  unsigned uid = DECL_UID(decl);
  if (finished_bodies.count(uid)) {
    return;
  }
  for (auto it = body_stack.rbegin(); it != body_stack.rend(); ++it) {
    if (it->uid == uid) {
      return;
    }
  }
  body_stack.push_back(BodyFrame { uid, classify_body(decl), own.compiler_time(), 0 });
}

void on_start_parse_function(void *gcc_data, void *)
{
  OwnTime own(Hook::ParseStart);
  tree decl = static_cast<tree>(gcc_data);
  // The C++ front end reports error_mark_node for invalid declarators.
  if (decl && TREE_CODE(decl) == FUNCTION_DECL) {
    started_by_parser.insert(DECL_UID(decl));
  }
}

void on_finish_parse_function(void *gcc_data, void *)
{
  OwnTime own(Hook::BodyEnd);
  tree decl = static_cast<tree>(gcc_data);
  std::uint64_t t = own.compiler_time();
  if (!previous_set_current_function || !decl || TREE_CODE(decl) != FUNCTION_DECL) {
    return;
  }
  unsigned uid = DECL_UID(decl);
  std::size_t i = body_stack.size();
  while (i > 0 && body_stack[i - 1].uid != uid) {
    --i;
  }
  if (i == 0) {
    ++bodies_unmatched;
    return;
  }
  --i;
  if (body_stack.size() > i + 1) {
    // Bodies that started in this one and never ended. When they were left is
    // not known, so their time is nobody's.
    std::uint64_t lost = t - body_stack[i + 1].start;
    bodies_dropped += body_stack.size() - (i + 1);
    bodies_dropped_ns += lost;
    body_stack[i].children_ns += lost;
    body_stack.resize(i + 1);
  }
  Body body {};
  body.kind = body_stack[i].kind;
  body.clone = is_cxx && DECL_LANG_SPECIFIC(decl) && DECL_CLONED_FUNCTION_P(decl);
  body.inclusive_ns = t - body_stack[i].start;
  body.self_ns = body.inclusive_ns - std::min(body.inclusive_ns, body_stack[i].children_ns);
  finished_bodies.insert(uid);
  // Looking up the name can make the front end process another body, which
  // takes none of the compiler's time.
  FunctionStat &stat = function_stat(decl);
  stat.has_body = true;
  stat.body = body;
  body_stack.resize(i);
  if (!body_stack.empty()) {
    body_stack.back().children_ns += body.inclusive_ns;
  }
}

// Only for C and C++: other front ends do not report the end of a body, and
// lto1 reads bodies instead of processing them.
void hook_bodies()
{
  if (&parse_in) {
    is_cxx = std::strncmp(lang_hooks.name, "GNU C++", 7) == 0 || std::strcmp(lang_hooks.name, "GNU Objective-C++") == 0;
    previous_set_current_function = targetm.set_current_function;
    targetm.set_current_function = on_set_current_function;
  }
}

// ---------------------------------------------------------------------------
// Garbage collection
//
// ggc_collect() runs at the end of passes, so a large collection would be
// charged to whichever pass and function happened to trigger it. Count it as
// a child of the running pass instead, which removes it from that pass's self
// time, and report it separately.

void on_ggc_start(void *, void *) { gc_start = now_ns(); }

void on_ggc_end(void *, void *)
{
  if (!gc_start) {
    return;
  }
  std::uint64_t dt = now_ns() - gc_start;
  gc_events.emplace_back(gc_start, dt);
  gc_start = 0;
  gc_ns += dt;
  ++gc_count;
  if (own_depth > 0) {
    own_gc_ns += dt;
  }
  if (!pass_stack.empty()) {
    pass_stack.back().children_ns += dt;
    pass_stats[pass_stack.back().stat].gc_ns += dt;
  }
  if (!body_stack.empty()) {
    body_stack.back().children_ns += dt;
  }
}

// ---------------------------------------------------------------------------
// Milestones

void on_start_unit(void *, void *)
{
  set_once(marks.start_unit, now_ns());
  hook_preprocessor();
}
void on_all_ipa_passes_start(void *, void *) { set_once(marks.ipa_start, now_ns()); }
void on_all_ipa_passes_end(void *, void *) { marks.ipa_end = now_ns(); }
// ALL_PASSES_START/END bracket the per-function pipeline of each function.
void on_all_passes_start(void *, void *) { set_once(marks.first_all_passes, now_ns()); }
void on_all_passes_end(void *, void *) { marks.last_all_passes_end = now_ns(); }
void on_finish_unit(void *, void *)
{
  marks.finish_unit = now_ns();
  OwnTime own(Hook::DirectiveFiles);
  find_directive_files();
}

// ---------------------------------------------------------------------------
// JSON

// Minimal streaming writer.
class JsonWriter
{
public:
  const std::string &str() const { return out_; }

  JsonWriter &begin_object()
  {
    value_prefix();
    out_ += '{';
    first_.push_back(true);
    return *this;
  }

  JsonWriter &end_object()
  {
    out_ += '}';
    first_.pop_back();
    return *this;
  }

  JsonWriter &begin_array()
  {
    value_prefix();
    out_ += '[';
    first_.push_back(true);
    return *this;
  }

  JsonWriter &end_array()
  {
    out_ += ']';
    first_.pop_back();
    return *this;
  }

  JsonWriter &key(const char *k)
  {
    separator();
    write_string(k);
    out_ += ':';
    after_key_ = true;
    return *this;
  }

  JsonWriter &value(const char *s)
  {
    value_prefix();
    if (s) {
      write_string(s);
    } else {
      out_ += "null";
    }
    return *this;
  }

  JsonWriter &value(const std::string &s) { return value(s.c_str()); }

  JsonWriter &value(bool b)
  {
    value_prefix();
    out_ += b ? "true" : "false";
    return *this;
  }

  JsonWriter &value(std::uint64_t n)
  {
    value_prefix();
    char buf[32];
    std::snprintf(buf, sizeof buf, "%" PRIu64, n);
    out_ += buf;
    return *this;
  }

  JsonWriter &value(std::int64_t n)
  {
    value_prefix();
    char buf[32];
    std::snprintf(buf, sizeof buf, "%" PRId64, n);
    out_ += buf;
    return *this;
  }

  JsonWriter &value(int n) { return value(static_cast<std::int64_t>(n)); }
  JsonWriter &value(unsigned n) { return value(static_cast<std::uint64_t>(n)); }

  JsonWriter &null()
  {
    value_prefix();
    out_ += "null";
    return *this;
  }

  // Insert already-serialized JSON (e.g. GCC's own timevar report).
  JsonWriter &raw(const std::string &json)
  {
    value_prefix();
    out_ += json;
    return *this;
  }

  template <typename T>
  JsonWriter &field(const char *k, const T &v)
  {
    key(k);
    return value(v);
  }

private:
  std::string out_;
  std::vector<bool> first_;
  bool after_key_ = false;

  void separator()
  {
    if (!first_.empty()) {
      if (!first_.back()) {
        out_ += ',';
      }
      first_.back() = false;
    }
  }

  void value_prefix()
  {
    if (after_key_) {
      after_key_ = false;
    } else {
      separator();
    }
  }

  void write_string(const char *s)
  {
    out_ += '"';
    for (; *s; ++s) {
      unsigned char c = static_cast<unsigned char>(*s);
      switch (c) {
      case '"':
        out_ += "\\\"";
        break;
      case '\\':
        out_ += "\\\\";
        break;
      case '\n':
        out_ += "\\n";
        break;
      case '\r':
        out_ += "\\r";
        break;
      case '\t':
        out_ += "\\t";
        break;
      default:
        if (c < 0x20) {
          char buf[8];
          std::snprintf(buf, sizeof buf, "\\u%04x", c);
          out_ += buf;
        } else {
          out_ += static_cast<char>(c);
        }
      }
    }
    out_ += '"';
  }
};

// ---------------------------------------------------------------------------
// Output

void write_mark(JsonWriter &w, const char *name, std::uint64_t t)
{
  w.key(name);
  if (t) {
    w.value(t);
  } else {
    w.null();
  }
}

template <typename F>
std::string capture(F fn)
{
  char *buf = nullptr;
  std::size_t len = 0;
  FILE *mem = open_memstream(&buf, &len);
  if (!mem) {
    return std::string();
  }
  fn(mem);
  std::fclose(mem);
  std::string result(buf, len);
  std::free(buf);
  return result;
}

// Writes the timevar report, then releases the timer if this plugin created it
// so that GCC does not print -ftime-report output that the user did not ask for.
void write_timevars(JsonWriter &w)
{
  w.key("timevars");
  if (!g_timer) {
    w.null();
    return;
  }
#if GCCPLUGIN_VERSION_MAJOR >= 14
  std::string json = capture([](FILE *fp) {
#if GCCPLUGIN_VERSION_MAJOR >= 15
    std::unique_ptr<json::value> report = g_timer->make_json();
    if (report) {
      report->dump(fp, false);
    }
#else
    json::value *report = g_timer->make_json();
    if (report) {
      report->dump(fp, false);
      delete report;
    }
#endif
  });
  if (json.empty()) {
    w.null();
  } else {
    w.begin_object().field("format", "gcc-json").key("data").raw(json).end_object();
  }
#else
  // Before GCC 14 only the text report exists. It needs TV_TOTAL stopped,
  // which is only safe when the timer is ours.
  if (!timer_owned) {
    w.null();
    return;
  }
  g_timer->stop(TV_TOTAL);
  std::string text = capture([](FILE *fp) { g_timer->print(fp); });
  w.begin_object().field("format", "gcc-text").field("data", text).end_object();
#endif
  if (timer_owned) {
    delete g_timer;
    g_timer = nullptr;
  }
}

std::string read_cmdline()
{
  std::string result;
  int fd = open("/proc/self/cmdline", O_RDONLY | O_CLOEXEC);
  if (fd < 0) {
    return result;
  }
  char buf[4096];
  ssize_t n;
  while ((n = read(fd, buf, sizeof buf)) > 0) {
    result.append(buf, static_cast<std::size_t>(n));
  }
  close(fd);
  return result;
}

void write_argv(JsonWriter &w)
{
  w.key("argv").begin_array();
  std::string cmdline = read_cmdline();
  std::size_t start = 0;
  while (start < cmdline.size()) {
    std::size_t end = cmdline.find('\0', start);
    if (end == std::string::npos) {
      end = cmdline.size();
    }
    w.value(cmdline.substr(start, end - start));
    start = end + 1;
  }
  w.end_array();
}

const char *pass_type_name(int type)
{
  switch (type) {
  case GIMPLE_PASS:
    return "gimple";
  case RTL_PASS:
    return "rtl";
  case SIMPLE_IPA_PASS:
    return "simple_ipa";
  case IPA_PASS:
    return "ipa";
  default:
    return "unknown";
  }
}

// mkdir -p
void make_dirs(const std::string &path)
{
  for (std::size_t pos = 1; pos <= path.size(); ++pos) {
    if (pos == path.size() || path[pos] == '/') {
      mkdir(path.substr(0, pos).c_str(), 0755);
    }
  }
}

// errno tells why it failed.
bool write_file_atomically(const std::string &path, const std::string &contents)
{
  std::string tmp = path + ".tmp";
  int fd = open(tmp.c_str(), O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0644);
  if (fd < 0) {
    return false;
  }
  const char *p = contents.data();
  std::size_t left = contents.size();
  while (left > 0) {
    ssize_t n = write(fd, p, left);
    if (n < 0) {
      if (errno == EINTR) {
        continue;
      }
      int why = errno;
      close(fd);
      unlink(tmp.c_str());
      errno = why;
      return false;
    }
    p += n;
    left -= static_cast<std::size_t>(n);
  }
  if (close(fd) != 0 || rename(tmp.c_str(), path.c_str()) != 0) {
    int why = errno;
    unlink(tmp.c_str());
    errno = why;
    return false;
  }
  return true;
}

// Every function, in a compact form: file paths are listed once, and each
// function is [name, assembler name or null, file index or -1, line,
// passes_ns, flags] with flags 1 = comdat, 2 = public, 4 = declared inline.
void write_functions(JsonWriter &w)
{
  // The three lists are parallel.
  std::vector<const FunctionStat *> functions;
  functions.reserve(function_stats.size());
  for (const auto &entry : function_stats) {
    functions.push_back(&entry.second);
  }
  std::vector<std::string> files;
  std::unordered_map<std::string, std::size_t> file_index;
  w.key("functions").begin_object();
  w.key("list").begin_array();
  for (const FunctionStat *stat : functions) {
    const FunctionStat &f = *stat;
    w.begin_array();
    w.value(f.name);
    if (f.asm_name.empty()) {
      w.null();
    } else {
      w.value(f.asm_name);
    }
    if (f.file.empty()) {
      w.value(-1);
    } else {
      auto it = file_index.find(f.file);
      if (it == file_index.end()) {
        it = file_index.emplace(f.file, files.size()).first;
        files.push_back(f.file);
      }
      w.value(static_cast<std::uint64_t>(it->second));
    }
    w.value(f.line);
    w.value(f.passes_ns);
    w.value((f.comdat ? 1 : 0) | (f.is_public ? 2 : 0) | (f.declared_inline ? 4 : 0));
    w.end_array();
  }
  w.end_array();
  w.key("files").begin_array();
  for (const std::string &file : files) {
    w.value(file);
  }
  w.end_array();
  // Parallel to "list": each function's [pass index, self ns] for every pass
  // run on it, the index into the record's "passes".
  w.key("passes").begin_array();
  for (const FunctionStat *stat : functions) {
    w.begin_array();
    for (const auto &e : stat->by_pass) {
      w.begin_array().value(static_cast<std::uint64_t>(e.first)).value(e.second).end_array();
    }
    w.end_array();
  }
  w.end_array();
  // Parallel to "list": the front end's time in the function's body as [kind
  // (a BodyKind), 1 for a clone, inclusive ns, self ns], null without one.
  w.key("bodies").begin_array();
  for (const FunctionStat *stat : functions) {
    const FunctionStat &f = *stat;
    if (!f.has_body) {
      w.null();
      continue;
    }
    w.begin_array();
    w.value(static_cast<int>(f.body.kind));
    w.value(f.body.clone ? 1 : 0);
    w.value(f.body.inclusive_ns);
    w.value(f.body.self_ns);
    w.end_array();
  }
  w.end_array();
  w.end_object();
}

void write_includes(JsonWriter &w)
{
  w.key("includes");
  if (include_nodes.empty()) {
    w.null();
    return;
  }
  w.begin_object();
  w.key("files").begin_array();
  for (const std::string &file : include_files) {
    struct stat st;
    w.begin_object();
    w.field("path", file);
    w.key("bytes");
    if (stat(file.c_str(), &st) == 0) {
      w.value(static_cast<std::uint64_t>(st.st_size));
    } else {
      w.null();
    }
    w.end_object();
  }
  w.end_array();
  // [file index, parent node index or -1, inclusive preprocessing ns]
  w.key("nodes").begin_array();
  for (const IncludeNode &node : include_nodes) {
    w.begin_array();
    w.value(static_cast<std::uint64_t>(node.file));
    w.value(node.parent);
    w.value(node.leave > node.enter ? node.leave - node.enter : static_cast<std::uint64_t>(0));
    w.end_array();
  }
  w.end_array();
  // [includer node or -1, directive, name as written, 1 for <...>, line, node entered or -1]
  w.key("directives").begin_array();
  for (const IncludeDirective &d : include_directives) {
    w.begin_array();
    w.value(d.includer);
    w.value(d.directive);
    w.value(d.name);
    w.value(d.angle ? 1 : 0);
    w.value(d.line);
    w.value(d.target);
    w.end_array();
  }
  w.end_array();
  // Parallel to "directives": the file each names, an index into "files", -1
  // if not known.
  w.key("directive_files").begin_array();
  for (const IncludeDirective &d : include_directives) {
    w.value(static_cast<std::int64_t>(d.file));
  }
  w.end_array();
  w.end_object();
}

void on_finish(void *, void *)
{
  std::uint64_t finish_start = now_ns();
  while (!pass_stack.empty()) {
    close_frame(finish_start - own_ns);
    ++stale_pass_frames;
  }

  rusage usage {};
  getrusage(RUSAGE_SELF, &usage);

  char cwd[4096];
  if (!getcwd(cwd, sizeof cwd)) {
    cwd[0] = '\0';
  }

  JsonWriter w;
  w.begin_object();
  w.field("schema", kSchema);

  w.key("gcc").begin_object();
  w.field("version", gcc_ver->basever);
  w.field("datestamp", gcc_ver->datestamp);
  w.field("devphase", gcc_ver->devphase);
  w.field("revision", gcc_ver->revision);
  w.field("frontend", progname);
  w.field("language", lang_hooks.name);
  w.end_object();

  w.key("process").begin_object();
  w.field("pid", static_cast<std::int64_t>(getpid()));
  w.field("ppid", static_cast<std::int64_t>(getppid()));
  w.field("cwd", static_cast<const char *>(cwd));
  write_argv(w);
  w.end_object();

  w.key("unit").begin_object();
  w.field("main_input", main_input_filename);
  w.field("dump_base", dump_base_name);
  w.field("dump_dir", dump_dir_name);
  w.field("asm_output", asm_file_name);
  w.end_object();

  w.key("time").begin_object();
  w.field("start_ns", init_ns);
  w.field("end_ns", finish_start);
  w.field("user_ns", timeval_ns(usage.ru_utime));
  w.field("sys_ns", timeval_ns(usage.ru_stime));
  w.end_object();

  w.key("memory").begin_object();
  w.field("peak_rss_bytes", static_cast<std::uint64_t>(usage.ru_maxrss) * 1024u);
  w.end_object();

  w.key("gc").begin_object();
  w.field("count", gc_count);
  w.field("wall_ns", gc_ns);
  w.key("events").begin_array();
  for (const auto &e : gc_events) {
    w.begin_array().value(e.first).value(e.second).end_array();
  }
  w.end_array();
  w.end_object();

  w.key("phase_marks").begin_object();
  write_mark(w, "start_unit", marks.start_unit);
  write_mark(w, "first_pass", marks.first_pass);
  write_mark(w, "ipa_start", marks.ipa_start);
  write_mark(w, "ipa_end", marks.ipa_end);
  write_mark(w, "first_all_passes", marks.first_all_passes);
  write_mark(w, "last_all_passes_end", marks.last_all_passes_end);
  write_mark(w, "finish_unit", marks.finish_unit);
  w.end_object();

  w.key("own").begin_object();
  w.key("phases").begin_array();
  for (std::uint64_t ns : own_phase_ns) {
    w.value(ns);
  }
  w.end_array();
  // [what for, times, ns]
  w.key("hooks").begin_array();
  for (std::size_t i = 0; i < kHookCount; ++i) {
    w.begin_array().value(kHooks[i]).value(hook_stats[i].count).value(hook_stats[i].ns).end_array();
  }
  w.end_array();
  w.end_object();

  write_timevars(w);

  w.key("passes").begin_array();
  for (const PassStat &stat : pass_stats) {
    w.begin_object();
    w.field("name", stat.name);
    w.field("type", pass_type_name(stat.type));
    w.field("list", stat.list);
    w.field("parent", static_cast<std::int64_t>(stat.parent));
    w.field("instance", stat.instance);
    w.field("count", stat.count);
    w.field("inclusive_ns", stat.inclusive_ns);
    w.field("self_ns", stat.self_ns);
    w.field("gc_ns", stat.gc_ns);
    w.end_object();
  }
  w.end_array();

  write_functions(w);
  write_includes(w);

  w.key("status").begin_object();
  w.field("errors", seen_error());
  w.end_object();

  w.key("diagnostics").begin_object();
  w.field("markers_without_pass", markers_without_pass);
  w.field("stale_pass_frames", stale_pass_frames);
  w.field("bodies_unmatched", bodies_unmatched);
  w.field("bodies_dropped", bodies_dropped);
  w.field("bodies_dropped_ns", bodies_dropped_ns);
  w.field("bodies_open", static_cast<std::uint64_t>(body_stack.size()));
  w.field("timer_owned", timer_owned);
  w.field("finish_ns", now_ns() - finish_start);
  w.end_object();

  w.end_object();

  std::string dir = config.out_dir + "/inv";
  make_dirs(dir);
  std::string path = dir + "/" + std::to_string(getpid()) + "-" + std::to_string(init_ns) + ".json";
  if (!write_file_atomically(path, w.str())) {
    // Not GCC's diagnostics: the compilation is not affected.
    std::fprintf(stderr, "gnumonic: cannot write %s: %s\n", path.c_str(), xstrerror(errno));
  }
}

// ---------------------------------------------------------------------------
// Initialisation

bool parse_args(const plugin_name_args *args)
{
  for (int i = 0; i < args->argc; ++i) {
    const plugin_argument &arg = args->argv[i];
    if (std::strcmp(arg.key, "out") == 0 && arg.value && arg.value[0]) {
      config.out_dir = arg.value;
    } else if (std::strcmp(arg.key, "timevars") == 0 && arg.value
      && (std::strcmp(arg.value, "0") == 0 || std::strcmp(arg.value, "1") == 0)) {
      config.timevars = arg.value[0] == '1';
    } else if (std::strcmp(arg.key, "disable-version-check") == 0 && !arg.value) {
      config.version_check = false;
    } else {
      error("unrecognized gnumonic plugin option %<-fplugin-arg-%s-%s%>", args->base_name, arg.key);
      return false;
    }
  }
  if (config.out_dir.empty()) {
    error("gnumonic plugin requires %<-fplugin-arg-%s-out=DIR%>", args->base_name);
    return false;
  }
  return true;
}

// Takes this plugin's own options out of the command line GCC saved, which it
// writes into objects (DW_AT_producer with -g, -frecord-gcc-switches, the
// options of an LTO object). They name the session, so every measurement would
// produce different objects. GCC has acted on the options by now.
void forget_own_options(const plugin_name_args *args)
{
  const std::string arg_prefix = std::string(args->base_name) + "-";
  unsigned kept = 0;
  for (unsigned i = 0; i < save_decoded_options_count; ++i) {
    const cl_decoded_option &option = save_decoded_options[i];
    bool own = option.arg
      && ((option.opt_index == OPT_fplugin_ && std::strcmp(option.arg, args->full_name) == 0)
        || (option.opt_index == OPT_fplugin_arg_
          && std::strncmp(option.arg, arg_prefix.c_str(), arg_prefix.size()) == 0));
    if (!own) {
      save_decoded_options[kept++] = option;
    }
  }
  save_decoded_options_count = kept;
}

} // namespace

int plugin_init(plugin_name_args *args, plugin_gcc_version *version)
{
  init_ns = now_ns();
  if (!parse_args(args)) {
    return 1;
  }
  if (config.version_check && !plugin_default_version_check(version, &gcc_version)) {
    error("plugin %qs is built for a different version of GCC", args->base_name);
    return 1;
  }
  gcc_ver = version;
  forget_own_options(args);

  // Plugins are initialised before toplev starts the timers. Enable timevars
  // unless GCC will create (and print) them itself for the user.
  timer_owned = config.timevars && !(time_report || !quiet_flag || flag_detailed_statistics) && !g_timer;
  if (timer_owned) {
    timevar_init();
    // initialize_plugins() runs plugin_init between timevar_push and
    // timevar_pop of TV_PLUGIN_INIT. The push was a no-op without a timer, so
    // balance the pending pop, which would otherwise pop an empty stack.
    timevar_push(TV_PLUGIN_INIT);
  }

  register_markers();
  hook_bodies();

  const char *name = args->base_name;
  register_callback(name, PLUGIN_PASS_EXECUTION, on_pass_execution, nullptr);
  register_callback(name, PLUGIN_OVERRIDE_GATE, on_override_gate, nullptr);
  register_callback(name, PLUGIN_START_PARSE_FUNCTION, on_start_parse_function, nullptr);
  register_callback(name, PLUGIN_FINISH_PARSE_FUNCTION, on_finish_parse_function, nullptr);
  register_callback(name, PLUGIN_GGC_START, on_ggc_start, nullptr);
  register_callback(name, PLUGIN_GGC_END, on_ggc_end, nullptr);
  register_callback(name, PLUGIN_START_UNIT, on_start_unit, nullptr);
  register_callback(name, PLUGIN_ALL_IPA_PASSES_START, on_all_ipa_passes_start, nullptr);
  register_callback(name, PLUGIN_ALL_IPA_PASSES_END, on_all_ipa_passes_end, nullptr);
  register_callback(name, PLUGIN_ALL_PASSES_START, on_all_passes_start, nullptr);
  register_callback(name, PLUGIN_ALL_PASSES_END, on_all_passes_end, nullptr);
  register_callback(name, PLUGIN_FINISH_UNIT, on_finish_unit, nullptr);
  register_callback(name, PLUGIN_FINISH, on_finish, nullptr);
  return 0;
}
