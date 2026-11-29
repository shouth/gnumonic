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
//     body, the self time of each optimization pass run on it, how many
//     instructions it was compiled to, and how often and into how many
//     instructions it was inlined
//   - in C++, through which templates and from where in the source each
//     function's body came to be processed, and samples of what the front end
//     worked on, with the same for templates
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
#include <atomic>
#include <cerrno>
#include <cinttypes>
#include <csignal>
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
#include <sys/syscall.h>
#include <unistd.h>

#include <gcc-plugin.h>

#include <context.h>
#include <coretypes.h>
#include <function.h>
#include <input.h>
#include <langhooks.h>
#include <memmodel.h>
// In this order, each needing the one before: not sorted.
// clang-format off
#include <rtl.h>
#include <emit-rtl.h>
// clang-format on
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
extern struct tinst_level *current_instantiation(void) __attribute__((weak));
extern const char *type_as_string(tree, int) __attribute__((weak));
extern const char *expr_as_string(tree, int) __attribute__((weak));
extern const char *decl_as_string(tree, int) __attribute__((weak));
// Its parameter is not the same in all versions.
extern decltype(most_general_template) most_general_template __attribute__((weak));
extern void walk_specializations(bool, void (*)(bool, spec_entry *, void *), void *) __attribute__((weak));
#if GCCPLUGIN_VERSION_MAJOR >= 14
#include <json.h>
#endif

int plugin_is_GPL_compatible;

namespace {

constexpr const char *kSchema = "gnumonic.invocation/11";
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
  bool sampling = true;
  // For tests: the functions with a body are mangled, too, so that what
  // tells them apart can be checked against their mangled names. Mangling a
  // function that GCC does not emit can fail on what GCC does not mangle.
  bool verify_identities = false;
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
  // Where it ends (of a template's instance, the template's body), 0 if not known.
  int end_line;
};

struct FunctionStat
{
  std::string name;
  // Assembler (mangled) name; identifies the same function across units.
  // Empty when GCC had not assigned it (reading it would mangle the name).
  std::string asm_name;
  std::string file;
  int line = 0;
  // What tells the function in the source apart, the same in all units, for
  // one with a body in the unit: of a constructor's or destructor's variants,
  // that of the one they are made from. 0 when not known.
  std::uint64_t identity = 0;
  // With verify-identities, the mangled name of the same.
  std::string mangled;
  // Linkage, for telling functions that every user compiles (inline
  // functions, template instances) from functions defined once.
  bool comdat = false;
  bool is_public = false;
  bool declared_inline = false;
  // Of one with a body: whether every unit that uses it compiles it (inline,
  // a template's instance, or made by the compiler), as the source tells.
  bool everywhere = false;
  // Self time of optimization passes run on this function.
  std::uint64_t passes_ns = 0;
  // The same by pass (index into pass_stats), in the order first run; a
  // function runs some tens of passes, so a linear search is cheap.
  std::vector<std::pair<std::size_t, std::uint64_t>> by_pass;
  bool has_body = false;
  Body body {};
  // How its body came to be processed (index into requests), -1 when no
  // template is involved.
  long request = -1;
  // Instructions it was compiled to (but debug ones), as final has them.
  std::uint64_t insns = 0;
  // Copies of its body that inlining left in other functions' instructions,
  // and how many instructions those are, with what was inlined into them.
  std::uint64_t inlined_copies = 0;
  std::uint64_t inlined_insns = 0;
  // Of its own instructions, those of each function inlined into it (by the
  // uid of its declaration), the outermost one an instruction is of: the
  // copies, and their instructions. They add up to those it has of others.
  struct Inlined
  {
    unsigned uid;
    std::uint64_t copies;
    std::uint64_t insns;
  };
  std::vector<Inlined> inlined_into;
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
  long request;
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

bool is_cxx;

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
  DirectiveFiles,
  Samples,
  Code,
  // Taking a sample, in the signal handler.
  Sampling
};
const char *const kHooks[] = { "pass_start", "pass_end", "body_start", "body_end", "parse_start", "include",
  "file_change", "directive_files", "samples", "code", "sampling" };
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
    // The signal handler adds its own time only outside of this.
    std::atomic_signal_fence(std::memory_order_seq_cst);
  }
  OwnTime(const OwnTime &) = delete;
  OwnTime &operator=(const OwnTime &) = delete;
  ~OwnTime()
  {
    if (own_depth > 1) {
      --own_depth;
      return;
    }
    std::uint64_t ns = now_ns() - own_start - own_gc_ns;
    own_gc_ns = 0;
    HookStat &stat = hook_stats[static_cast<std::size_t>(m_hook)];
    ++stat.count;
    stat.ns += ns;
    own_phase_ns[current_phase()] += ns;
    own_ns += ns;
    // Only now may the signal handler add to the same.
    std::atomic_signal_fence(std::memory_order_seq_cst);
    own_depth = 0;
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
  // What GCC makes of a function (a clone, a variant) is that function.
  if (!stat.identity) {
    auto found = function_stats.find(DECL_UID(origin));
    if (found != function_stats.end()) {
      stat.identity = found->second.identity;
    }
  }
  stat.comdat = DECL_COMDAT(origin);
  stat.is_public = TREE_PUBLIC(origin);
  stat.declared_inline = DECL_DECLARED_INLINE_P(origin);
}

// ---------------------------------------------------------------------------
// Template requests
//
// Processing a template's instance makes the front end process others. GCC
// keeps that chain (the "required from here" of its errors), also for instances
// it puts off to the end of the unit, with the place in the source it starts
// at. The chains of a unit are kept as a tree: a place, then the templates'
// instances from the outermost one in. A function's body is at one node, that
// of the first to need it; later ones leave no trace.
//
// Timed are the bodies of functions only. What else the front end does
// (classes, overload resolution, declarations) is sampled: a timer's signal
// notes the chain at that moment, and where no template is involved the file.

enum class RequestKind
{
  // As numbered in the record.
  Function,
  Class,
  // Matching or substituting arguments of a template (overload resolution,
  // partial specializations, aliases...); told by the template, not by an instance.
  Template,
  Variable,
  // A place in the source.
  Place,
  // A file, of samples without a chain.
  File
};

// What is in a chain.
struct RequestItem
{
  RequestKind kind;
  // Kept from being collected until it has a name (see name_requests).
  tree node;
  unsigned uid;
  std::string name;
  std::string file;
  int line;
  // Of a template: its arguments as far as they are known (kept like the node).
  std::vector<tree> arguments;
  std::string arguments_name;
  // Of a class: what it is told by in all units (see Identities).
  std::uint64_t identity;
};

struct Request
{
  long parent;
  std::size_t item;
  // Samples at this node.
  std::uint64_t cpu_ns;
  std::uint64_t samples;
  // Those of them taken while no function body was being processed.
  std::uint64_t outside_ns;
  std::uint64_t outside_samples;
};

std::vector<RequestItem> request_items;
std::unordered_map<const void *, std::size_t> request_item_of_tree;
std::unordered_map<std::string, std::size_t> request_item_of_place;
// By the bytes of the template and its arguments, which are kept.
std::unordered_map<std::string, std::size_t> request_item_of_arguments;
std::vector<Request> requests;
std::unordered_map<std::uint64_t, long> request_index;

long request_at(long parent, std::size_t item)
{
  std::uint64_t key = (static_cast<std::uint64_t>(parent + 1) << 32) | item;
  auto inserted = request_index.emplace(key, static_cast<long>(requests.size()));
  if (inserted.second) {
    requests.push_back(Request { parent, item, 0, 0, 0, 0 });
  }
  return inserted.first->second;
}

std::unordered_map<std::uint64_t, std::size_t> request_item_of_location;

std::size_t place_item_at(RequestKind kind, location_t loc)
{
  expanded_location place = expand_location(loc);
  std::string file = place.file ? place.file : "";
  int line = kind == RequestKind::Place ? place.line : 0;
  std::string key = file + ':' + std::to_string(line) + (kind == RequestKind::Place ? "p" : "f");
  auto inserted = request_item_of_place.emplace(std::move(key), request_items.size());
  if (inserted.second) {
    request_items.push_back(
      RequestItem { kind, NULL_TREE, 0, std::string(), std::move(file), line, std::vector<tree>(), std::string(), 0 });
  }
  return inserted.first->second;
}

// Few places are asked for again and again.
std::size_t place_item(RequestKind kind, location_t loc)
{
  std::uint64_t key = static_cast<std::uint64_t>(loc) * 2 + (kind == RequestKind::Place ? 1 : 0);
  auto found = request_item_of_location.find(key);
  if (found != request_item_of_location.end()) {
    return found->second;
  }
  std::size_t item = place_item_at(kind, loc);
  request_item_of_location.emplace(key, item);
  return item;
}

// A level of a chain, noted as a run of words: what it is of, how many of a
// template's arguments follow, and those. A level for matching names the
// template, which it keeps with the arguments in one of two forms. While they
// are deduced, some are not known yet.
typedef std::uintptr_t Word;
constexpr std::size_t kMaxArguments = 16;

Word word(tree t) { return reinterpret_cast<Word>(t); }
tree tree_of(Word w) { return reinterpret_cast<tree>(w); }

// Writes the arguments from `at` on, as far as there is room; packs are
// written as what they hold. Nothing is allocated (see on_sample).
std::size_t note_arguments(tree arguments, Word *at, std::size_t room)
{
  std::size_t count = 0;
  // Of the template itself, not of those around it.
  while (arguments && TREE_CODE(arguments) == TREE_VEC && TREE_VEC_LENGTH(arguments) > 0) {
    tree last = TREE_VEC_ELT(arguments, TREE_VEC_LENGTH(arguments) - 1);
    if (!last || TREE_CODE(last) != TREE_VEC) {
      break;
    }
    arguments = last;
  }
  if (!arguments || TREE_CODE(arguments) != TREE_VEC) {
    return 0;
  }
  for (int i = 0; i < TREE_VEC_LENGTH(arguments); ++i) {
    tree argument = TREE_VEC_ELT(arguments, i);
    tree pack = argument && ARGUMENT_PACK_P(argument) ? ARGUMENT_PACK_ARGS(argument) : NULL_TREE;
    int length = pack && TREE_CODE(pack) == TREE_VEC ? TREE_VEC_LENGTH(pack) : 1;
    for (int k = 0; k < length; ++k) {
      if (count == room) {
        return count;
      }
      at[count++] = word(pack ? TREE_VEC_ELT(pack, k) : argument);
    }
  }
  return count;
}

// Words for one level; 0 when there is no room.
std::size_t note_level(const tinst_level *level, Word *at, std::size_t room)
{
  if (room < 2 + kMaxArguments) {
    return 0;
  }
  tree node = level->tldcl;
  tree arguments = level->targs;
  if (!arguments && node && TREE_CODE(node) == TREE_LIST) {
    arguments = TREE_VALUE(node);
    node = TREE_PURPOSE(node);
  }
  at[0] = word(node);
  at[1] = node && TREE_CODE(node) == TEMPLATE_DECL ? note_arguments(arguments, at + 2, kMaxArguments) : 0;
  return 2 + at[1];
}

// False for what is not followed (constraints, say).
bool request_kind(tree node, RequestKind &kind)
{
  if (!node) {
    return false;
  }
  if (TYPE_P(node)) {
    kind = RequestKind::Class;
    return CLASS_TYPE_P(node);
  }
  switch (TREE_CODE(node)) {
  case FUNCTION_DECL:
    kind = RequestKind::Function;
    return true;
  case TEMPLATE_DECL:
    kind = RequestKind::Template;
    return true;
  case VAR_DECL:
  case FIELD_DECL:
    kind = RequestKind::Variable;
    return true;
  default:
    return false;
  }
}

// The item of what a level is of.
std::size_t request_item(RequestKind kind, tree node, const Word *arguments, std::size_t count)
{
  std::pair<std::unordered_map<std::string, std::size_t>::iterator, bool> of_arguments;
  if (count > 0) {
    std::string key(reinterpret_cast<const char *>(&node), sizeof node);
    key.append(reinterpret_cast<const char *>(arguments), count * sizeof *arguments);
    of_arguments = request_item_of_arguments.emplace(std::move(key), request_items.size());
    if (!of_arguments.second) {
      return of_arguments.first->second;
    }
  } else {
    auto inserted = request_item_of_tree.emplace(node, request_items.size());
    if (!inserted.second) {
      return inserted.first->second;
    }
  }
  unsigned uid = DECL_P(node) ? DECL_UID(node) : 0;
  std::vector<tree> list;
  for (std::size_t i = 0; i < count; ++i) {
    list.push_back(tree_of(arguments[i]));
  }
  request_items.push_back(
    RequestItem { kind, node, uid, std::string(), std::string(), 0, std::move(list), std::string(), 0 });
  return request_items.size() - 1;
}

// The node of `node` under `parent`, which is `parent` itself when that is of
// the same or it is not followed.
long request_of(long parent, tree node, const Word *arguments, std::size_t count)
{
  RequestKind kind;
  if (!request_kind(node, kind)) {
    return parent;
  }
  std::size_t item = request_item(kind, node, arguments, count);
  if (parent >= 0 && requests[parent].item == item) {
    return parent;
  }
  return request_at(parent, item);
}

// A chain from the innermost level out, and the place its outermost level is
// at. Most chains begin as the one before, from the outside.
long request_of_chain(const Word *words, std::size_t count, location_t place)
{
  struct Level
  {
    std::vector<Word> words;
    long request;
  };
  static std::vector<Level> last;
  static std::size_t last_count;
  static location_t last_place;
  static long last_start = -1;
  static std::vector<std::size_t> levels;
  levels.clear();
  for (std::size_t at = 0; at < count; at += 2 + words[at + 1]) {
    levels.push_back(at);
  }
  bool same = last_start >= 0 && place == last_place;
  if (!same) {
    last_start = request_at(-1, place_item(RequestKind::Place, place));
    last_place = place;
  }
  long request = last_start;
  std::size_t depth = 0;
  for (; !levels.empty(); ++depth) {
    const Word *level = words + levels.back();
    std::size_t length = 2 + level[1];
    levels.pop_back();
    same = same && depth < last_count && last[depth].words.size() == length
      && std::equal(level, level + length, last[depth].words.begin());
    if (same) {
      request = last[depth].request;
      continue;
    }
    request = request_of(request, tree_of(level[0]), level + 2, level[1]);
    if (depth == last.size()) {
      last.emplace_back();
    }
    last[depth].words.assign(level, level + length);
    last[depth].request = request;
  }
  last_count = depth;
  return request;
}

// How the body of a function that starts now came to be processed.
long current_request(tree decl)
{
  static std::vector<Word> words;
  std::size_t count = 0;
  location_t place = UNKNOWN_LOCATION;
  for (const tinst_level *level = current_instantiation(); level; level = level->next) {
    words.resize(std::max(words.size(), count + 2 + kMaxArguments));
    count += note_level(level, words.data() + count, words.size() - count);
    place = level->locus;
  }
  if (count == 0) {
    return -1;
  }
  return request_of(request_of_chain(words.data(), count, place), decl, nullptr, 0);
}

// Samples are taken in a signal handler, which can only note what GCC's
// variables hold; they are put into the tree at the next function body or
// garbage collection, while the trees they refer to are still there.

struct Sample
{
  std::uint64_t cpu_ns;
  // Of its chain, or where the front end is when it has none.
  location_t place;
  // How many words its chain is.
  std::uint32_t words;
  // Taken while no function body was being processed.
  bool outside;
};

constexpr long kSampleNs = 1000000;
constexpr std::size_t kMaxSamples = 1 << 16;
constexpr std::size_t kMaxSampleWords = 1 << 21;
Sample *samples;
Word *sample_words;
volatile std::size_t sample_count;
volatile std::size_t sample_word_count;
volatile sig_atomic_t sampling;
// How many function bodies are being processed, for the signal handler.
volatile sig_atomic_t bodies_open_now;
int sample_timer;
std::uint64_t sample_cpu;
// Of samples taken while the source was preprocessed, which C++ does before all else.
std::uint64_t samples_lexing_ns;
// Of those there was no room for.
std::uint64_t samples_lost_ns;
std::uint64_t samples_taken;

std::uint64_t thread_cpu_ns()
{
  timespec ts;
  clock_gettime(CLOCK_THREAD_CPUTIME_ID, &ts);
  return static_cast<std::uint64_t>(ts.tv_sec) * 1000000000u + static_cast<std::uint64_t>(ts.tv_nsec);
}

void on_sample(int, siginfo_t *, void *)
{
  if (!sampling) {
    return;
  }
  int saved_errno = errno;
  std::uint64_t cpu = thread_cpu_ns();
  std::uint64_t ns = cpu - sample_cpu;
  sample_cpu = cpu;
  // The plugin's own work and garbage collections are known exactly.
  if (own_depth == 0 && !gc_start) {
    // What taking it takes is the plugin's own too; the frames of passes and
    // bodies leave it out by own_ns, as that of the plugin's callbacks.
    std::uint64_t started = now_ns();
    std::size_t n = sample_count;
    std::size_t first = sample_word_count;
    std::size_t at = first;
    location_t place = input_location;
    const tinst_level *level = current_instantiation();
    while (level) {
      std::size_t words = note_level(level, sample_words + at, kMaxSampleWords - at);
      if (words == 0) {
        break;
      }
      at += words;
      place = level->locus;
      level = level->next;
    }
    if (n < kMaxSamples && !level) {
      samples[n] = Sample { ns, place, static_cast<std::uint32_t>(at - first), bodies_open_now == 0 };
      sample_word_count = at;
      sample_count = n + 1;
    } else {
      samples_lost_ns += ns;
    }
    std::uint64_t took = now_ns() - started;
    HookStat &stat = hook_stats[static_cast<std::size_t>(Hook::Sampling)];
    ++stat.count;
    stat.ns += took;
    own_phase_ns[current_phase()] += took;
    own_ns += took;
  }
  errno = saved_errno;
}

// Keeps the handler away while the samples are read.
class SamplesHeld
{
public:
  SamplesHeld()
  {
    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set, SIGPROF);
    sigprocmask(SIG_BLOCK, &set, &m_previous);
  }
  SamplesHeld(const SamplesHeld &) = delete;
  SamplesHeld &operator=(const SamplesHeld &) = delete;
  ~SamplesHeld()
  {
    sample_count = 0;
    sample_word_count = 0;
    sigprocmask(SIG_SETMASK, &m_previous, nullptr);
  }

private:
  sigset_t m_previous;
};

void collect_samples()
{
  if (sample_count == 0) {
    return;
  }
  OwnTime own(Hook::Samples);
  SamplesHeld held;
  const Word *words = sample_words;
  for (std::size_t i = 0; i < sample_count; ++i) {
    const Sample &s = samples[i];
    long request = s.words > 0 ? request_of_chain(words, s.words, s.place)
                               : request_at(-1, place_item(RequestKind::File, s.place));
    words += s.words;
    Request &r = requests[request];
    r.cpu_ns += s.cpu_ns;
    ++r.samples;
    if (s.outside) {
      r.outside_ns += s.cpu_ns;
      ++r.outside_samples;
    }
    ++samples_taken;
  }
}

// Samples since the last file change, when there is another one.
void samples_were_lexing()
{
  if (sample_count == 0) {
    return;
  }
  SamplesHeld held;
  for (std::size_t i = 0; i < sample_count; ++i) {
    samples_lexing_ns += samples[i].cpu_ns;
    ++samples_taken;
  }
}

// Without librt, which the timer functions of older glibcs are in and which
// GCC need not have loaded.
void start_sampling()
{
#if defined(__linux__) && defined(__LP64__) && defined(SYS_timer_create)
  struct sigaction previous;
  if (!config.sampling || !is_cxx || &current_instantiation == nullptr
    || sigaction(SIGPROF, nullptr, &previous) != 0 || (previous.sa_flags & SA_SIGINFO)
    || previous.sa_handler != SIG_DFL) {
    return;
  }
  samples = XNEWVEC(Sample, kMaxSamples);
  sample_words = XNEWVEC(Word, kMaxSampleWords);
  struct sigaction action = {};
  action.sa_sigaction = on_sample;
  action.sa_flags = SA_SIGINFO | SA_RESTART;
  sigemptyset(&action.sa_mask);
  // It stays, as a signal can still be on its way when the timer is gone.
  if (sigaction(SIGPROF, &action, nullptr) != 0) {
    return;
  }
  sigevent event {};
  event.sigev_notify = SIGEV_SIGNAL;
  event.sigev_signo = SIGPROF;
  if (syscall(SYS_timer_create, CLOCK_MONOTONIC, &event, &sample_timer) != 0) {
    return;
  }
  itimerspec interval {};
  interval.it_interval.tv_nsec = kSampleNs;
  interval.it_value = interval.it_interval;
  sample_cpu = thread_cpu_ns();
  sampling = 1;
  syscall(SYS_timer_settime, sample_timer, 0, &interval, nullptr);
#endif
}

// Numbers for types that are the same in all units, without writing out the
// names of all classes, which takes a good part of the time that their
// instantiation does: a class is told by its template and the numbers of its
// arguments. What types are made of in other ways is told by its name.
class Identities
{
public:
  // A function by where it is (its class or namespace), its name, its
  // template arguments and the types of its parameters: what mangling tells
  // it by, without mangling it.
  std::uint64_t of_function(tree decl)
  {
    std::uint64_t id = combine(of_scope(DECL_CONTEXT(decl)), of_string(DECL_NAME(decl) ? IDENTIFIER_POINTER(DECL_NAME(decl)) : ""));
    tree type = TREE_TYPE(decl);
    if (DECL_LANG_SPECIFIC(decl) && DECL_TEMPLATE_INFO(decl) && DECL_USE_TEMPLATE(decl)) {
      // Its own arguments; those of its class are in the scope. Instances of
      // templates are told by their return types, too.
      // Not INNERMOST_TEMPLATE_ARGS, which calls into the C++ front end.
      tree arguments = DECL_TI_ARGS(decl);
      if (TMPL_ARGS_HAVE_MULTIPLE_LEVELS(arguments)) {
        arguments = TREE_VEC_ELT(arguments, TREE_VEC_LENGTH(arguments) - 1);
      }
      id = combine(id, of_arguments(arguments));
      id = combine(id, of_argument(TREE_TYPE(type)));
      // And by the template's own signature: two can make the same one.
      if (&most_general_template) {
        id = combine(id, of_function_template(most_general_template(DECL_TI_TEMPLATE(decl))));
      }
    }
    if (DECL_CONV_FN_P(decl)) {
      id = combine(id, of_argument(TREE_TYPE(type)));
    }
    // The object's parameter has the qualifiers of a member function.
    tree parameter = TYPE_ARG_TYPES(type);
    for (; parameter && parameter != void_list_node; parameter = TREE_CHAIN(parameter)) {
      id = combine(id, of_argument(TREE_VALUE(parameter)));
    }
    id = combine(id, parameter ? 8 : 9);
    if (FUNCTION_REF_QUALIFIED(type)) {
      id = combine(id, FUNCTION_RVALUE_QUALIFIED(type) ? 10 : 11);
    }
    return id;
  }

  std::uint64_t of_class(tree type)
  {
    auto found = m_of_class.find(type);
    if (found != m_of_class.end()) {
      return found->second;
    }
    tree info = CLASSTYPE_TEMPLATE_INFO(type);
    std::uint64_t id = combine(of_template(most_general_template(TI_TEMPLATE(info))), of_arguments(TI_ARGS(info)));
    m_of_class.emplace(type, id);
    return id;
  }

private:
  static std::uint64_t combine(std::uint64_t a, std::uint64_t b)
  {
    a ^= b + 0x9e3779b97f4a7c15u + (a << 6) + (a >> 2);
    a *= 0xff51afd7ed558ccdu;
    return a ^ (a >> 32);
  }

  // A function template by where it is defined: two of a name can make the
  // same signature, and what they are written in terms of (the names of
  // their parameters) depends on what came first in the unit. Not by its
  // file, whose path is written as the unit includes it.
  std::uint64_t of_function_template(tree tmpl)
  {
    if (!tmpl || TREE_CODE(tmpl) != TEMPLATE_DECL || !DECL_TEMPLATE_RESULT(tmpl)) {
      return 17;
    }
    expanded_location loc = expand_location(DECL_SOURCE_LOCATION(DECL_TEMPLATE_RESULT(tmpl)));
    return combine(combine(18, static_cast<std::uint64_t>(loc.line)), static_cast<std::uint64_t>(loc.column));
  }

  // A function's class or namespace, or the function a local class is in.
  std::uint64_t of_scope(tree scope)
  {
    if (!scope || TREE_CODE(scope) == TRANSLATION_UNIT_DECL) {
      return 12;
    }
    if (TREE_CODE(scope) == FUNCTION_DECL) {
      return combine(13, of_function(scope));
    }
    if (TYPE_P(scope)) {
      return combine(14, of_argument(scope));
    }
    const char *name = decl_as_string(scope, 0);
    std::uint64_t id = combine(15, of_string(name));
    if (std::strstr(name, "{anonymous}")) {
      id = combine(id, of_string(main_input_filename ? main_input_filename : ""));
    }
    return id;
  }

  static std::uint64_t of_string(const char *s)
  {
    std::uint64_t id = 0xcbf29ce484222325u;
    for (; *s; ++s) {
      id = (id ^ static_cast<unsigned char>(*s)) * 0x100000001b3u;
    }
    return id;
  }

  // By its name with its scope; where it is declared first is not the same in
  // all units. What is in an anonymous namespace is another in each.
  std::uint64_t of_template(tree tmpl)
  {
    auto found = m_of_template.find(tmpl);
    if (found != m_of_template.end()) {
      return found->second;
    }
    tree result = DECL_TEMPLATE_RESULT(tmpl);
    // GCC numbers unnamed ones.
    // Not TYPE_UNNAMED_P, which calls into the C++ front end in GCC 16.
    tree type_name = TYPE_NAME(TREE_TYPE(tmpl));
    bool unnamed = type_name && DECL_NAME(type_name) && IDENTIFIER_ANON_P(DECL_NAME(type_name));
    const char *name = unnamed ? type_as_string(TREE_TYPE(tmpl), 0) : lang_hooks.decl_printable_name(result, 1);
    std::uint64_t id = of_string(name);
    // Neither these nor local ones, whose function is not in the name, are
    // declared more than once.
    if (unnamed || decl_function_context(result)) {
      id = combine(id, static_cast<std::uint64_t>(expand_location(DECL_SOURCE_LOCATION(tmpl)).line));
    }
    if (std::strstr(name, "{anonymous}")) {
      id = combine(id, of_string(main_input_filename ? main_input_filename : ""));
    }
    m_of_template.emplace(tmpl, id);
    return id;
  }

  std::uint64_t of_arguments(tree arguments)
  {
    std::uint64_t id = 1;
    for (int i = 0; arguments && i < TREE_VEC_LENGTH(arguments); ++i) {
      id = combine(id, of_argument(TREE_VEC_ELT(arguments, i)));
    }
    return id;
  }

  std::uint64_t of_argument(tree t)
  {
    if (!t) {
      return 2;
    }
    if (TREE_CODE(t) == TREE_VEC) {
      return combine(3, of_arguments(t));
    }
    if (ARGUMENT_PACK_P(t)) {
      return combine(4, of_arguments(ARGUMENT_PACK_ARGS(t)));
    }
    auto found = m_of_argument.find(t);
    if (found != m_of_argument.end()) {
      return found->second;
    }
    std::uint64_t id = made_of(t);
    m_of_argument.emplace(t, id);
    return id;
  }

  std::uint64_t made_of(tree t)
  {
    // A value by what it is, not how it is written (a default, an enumerator,
    // a cast): those are the same argument.
    if (TREE_CODE(t) == INTEGER_CST) {
      std::uint64_t id = combine(16, of_argument(TYPE_MAIN_VARIANT(TREE_TYPE(t))));
      return combine(combine(id, TREE_INT_CST_LOW(t)), static_cast<std::uint64_t>(tree_int_cst_sgn(t)));
    }
    if (!TYPE_P(t)) {
      return of_string(DECL_P(t) ? decl_as_string(t, 0) : expr_as_string(t, 0));
    }
    // Aliases are what they name.
    tree type = TYPE_CANONICAL(t) ? TYPE_CANONICAL(t) : t;
    // Arrays have those of their elements.
    int quals = TYPE_QUALS(strip_array_types(type));
    std::uint64_t id;
    if (TYPE_REF_P(type) || TYPE_PTR_P(type)) {
      bool rvalue = TYPE_REF_P(type) && TYPE_REF_IS_RVALUE(type);
      id = combine(TYPE_PTR_P(type) ? 5 : rvalue ? 7
                                                 : 6,
        of_argument(TREE_TYPE(type)));
    } else if (CLASS_TYPE_P(type) && CLASSTYPE_TEMPLATE_INFO(type) && CLASSTYPE_TEMPLATE_INSTANTIATION(type)
      && !LAMBDA_TYPE_P(type)) {
      id = of_class(TYPE_MAIN_VARIANT(type));
    } else {
      id = of_string(type_as_string(TYPE_MAIN_VARIANT(type), 0));
      // Lambdas and local and unnamed classes are not told apart by their
      // names: by where they are, which is in their names otherwise.
      tree name = CLASS_TYPE_P(type) ? TYPE_NAME(TYPE_MAIN_VARIANT(type)) : NULL_TREE;
      if (name && DECL_P(name)
        && (LAMBDA_TYPE_P(type) || decl_function_context(name) || (DECL_NAME(name) && IDENTIFIER_ANON_P(DECL_NAME(name))))) {
        expanded_location loc = expand_location(DECL_SOURCE_LOCATION(name));
        id = combine(combine(id, static_cast<std::uint64_t>(loc.line)), static_cast<std::uint64_t>(loc.column));
        if (std::strstr(type_as_string(type, 0), "{anonymous}")) {
          id = combine(id, of_string(main_input_filename ? main_input_filename : ""));
        }
      }
    }
    return combine(id, static_cast<std::uint64_t>(quals));
  }

  std::unordered_map<const void *, std::uint64_t> m_of_class;
  std::unordered_map<const void *, std::uint64_t> m_of_template;
  std::unordered_map<const void *, std::uint64_t> m_of_argument;
};

// What GCC instantiated in this unit, whether or not a sample or a chain tells
// of it: its classes and variables, which have no body (the functions with one
// are those of templates' instances). It keeps them in tables; what is there
// from a precompiled header is of another unit.
struct ClassInstance
{
  // Index into class_templates.
  std::size_t of;
  std::uint64_t identity;
};

struct ClassTemplate
{
  std::string name;
  std::string file;
  int line;
};

std::vector<std::size_t> request_instances;
std::vector<ClassInstance> class_instances;
std::vector<ClassTemplate> class_templates;
std::unordered_map<const void *, std::size_t> class_template_index;
Identities *identities;
std::unordered_set<unsigned> precompiled_types;
std::unordered_set<unsigned> precompiled_variables;
void (*previous_read_pch)(cpp_reader *, const char *, int, const char *);

// The type or variable of an entry, if GCC instantiated it.
tree instance_of(bool decls, const spec_entry *entry)
{
  tree spec = entry->spec;
  if (!spec) {
    return NULL_TREE;
  }
  if (decls) {
    return TREE_CODE(spec) == VAR_DECL && DECL_TEMPLATE_INSTANTIATED(spec) ? spec : NULL_TREE;
  }
  // Those of alias templates are in the table, too, by the type they name.
  if (!CLASS_TYPE_P(spec) || DECL_ALIAS_TEMPLATE_P(entry->tmpl) || !CLASSTYPE_TEMPLATE_INFO(spec)) {
    return NULL_TREE;
  }
  return CLASSTYPE_TEMPLATE_INSTANTIATION(spec) && COMPLETE_TYPE_P(spec) ? spec : NULL_TREE;
}

void note_precompiled(bool decls, spec_entry *entry, void *)
{
  if (tree instance = instance_of(decls, entry)) {
    if (decls) {
      precompiled_variables.insert(DECL_UID(instance));
    } else {
      precompiled_types.insert(TYPE_UID(instance));
    }
  }
}

void on_read_pch(cpp_reader *reader, const char *name, int fd, const char *orig)
{
  previous_read_pch(reader, name, fd, orig);
  OwnTime own(Hook::Samples);
  walk_specializations(false, note_precompiled, nullptr);
  walk_specializations(true, note_precompiled, nullptr);
}

std::size_t class_template(tree tmpl)
{
  auto inserted = class_template_index.emplace(tmpl, class_templates.size());
  if (inserted.second) {
    expanded_location place = expand_location(DECL_SOURCE_LOCATION(DECL_TEMPLATE_RESULT(tmpl)));
    class_templates.push_back(
      ClassTemplate { type_as_string(TREE_TYPE(tmpl), 0), place.file ? place.file : "", place.line });
  }
  return inserted.first->second;
}

void note_instance(bool decls, spec_entry *entry, void *)
{
  tree instance = instance_of(decls, entry);
  if (!instance
    || (decls ? precompiled_variables.count(DECL_UID(instance)) : precompiled_types.count(TYPE_UID(instance)))) {
    return;
  }
  if (decls) {
    request_instances.push_back(request_item(RequestKind::Variable, instance, nullptr, 0));
  } else {
    class_instances.push_back(ClassInstance { class_template(entry->tmpl), identities->of_class(instance) });
  }
}

void note_instances()
{
  if (is_cxx && &walk_specializations) {
    identities = new Identities;
    walk_specializations(false, note_instance, nullptr);
    walk_specializations(true, note_instance, nullptr);
  }
}

// Names what is in the chains, all at once and before passes run, so that the
// same thing has the same name and what the front end knows is still there.
void name_requests()
{
  for (RequestItem &item : request_items) {
    tree node = item.node;
    item.node = NULL_TREE;
    if (!node) {
      continue;
    }
    for (tree argument : item.arguments) {
      item.arguments_name += item.arguments_name.empty() ? "" : ", ";
      item.arguments_name += !argument ? "?" : TYPE_P(argument) ? type_as_string(argument, 0)
                                                                : expr_as_string(argument, 0);
    }
    item.arguments.clear();
    tree decl = node;
    if (item.kind == RequestKind::Class) {
      item.name = type_as_string(node, 0);
      if (identities && CLASSTYPE_TEMPLATE_INFO(node)) {
        item.identity = identities->of_class(node);
      }
      decl = TYPE_NAME(node);
    } else if (item.kind == RequestKind::Template) {
      tree result = DECL_TEMPLATE_RESULT(node);
      if (result && TREE_CODE(result) == TYPE_DECL && CLASS_TYPE_P(TREE_TYPE(node)) && DECL_CLASS_TEMPLATE_P(node)) {
        item.name = type_as_string(TREE_TYPE(node), 0);
      } else {
        item.name = lang_hooks.decl_printable_name(result ? result : node, 1);
        // As its instances are named; arguments that are only parameters are
        // not always told.
        const char *id = DECL_NAME(node) ? IDENTIFIER_POINTER(DECL_NAME(node)) : "";
        std::size_t length = std::strlen(id);
        bool bare = item.name.size() >= length && item.name.compare(item.name.size() - length, length, id) == 0;
        if (PRIMARY_TEMPLATE_P(node) && (bare || item.name.empty() || item.name.back() != '>')) {
          item.name += bare && length > 0 && id[length - 1] == '<' ? " <...>" : "<...>";
        }
      }
    } else if (item.kind == RequestKind::Variable || !function_stats.count(item.uid)) {
      item.name = lang_hooks.decl_printable_name(node, 1);
    }
    if (decl && DECL_P(decl)) {
      expanded_location loc = expand_location(DECL_SOURCE_LOCATION(decl));
      item.file = loc.file ? loc.file : "";
      item.line = loc.line;
    }
  }
  request_item_of_tree.clear();
  request_item_of_arguments.clear();
  request_item_of_location.clear();
  delete identities;
  identities = nullptr;
}

bool front_end_done;

// The functions whose bodies the front end processed, until they are named.
std::vector<tree> body_decls;

// Tells the functions with a body apart, the same in all units, also those
// that no unit emits and so have no mangled name: in C++ by what mangling
// tells them by (Identities::of_function), in C by their names.
void name_bodies()
{
  if (is_cxx && !identities) {
    identities = new Identities;
  }
  int warn_abi_was = global_options.x_warn_abi;
  int warn_noexcept_type_was = global_options.x_warn_noexcept_type;
  global_options.x_warn_abi = 0;
  global_options.x_warn_noexcept_type = 0;
  for (tree decl : body_decls) {
    auto found = function_stats.find(DECL_UID(decl));
    if (found == function_stats.end() || found->second.identity) {
      continue;
    }
    FunctionStat &stat = found->second;
    tree source = decl;
    if (is_cxx && DECL_LANG_SPECIFIC(decl) && DECL_CLONED_FUNCTION_P(decl)) {
      source = DECL_CLONED_FUNCTION(decl);
    }
    if (is_cxx) {
      stat.identity = identities->of_function(source);
    } else {
      // FNV-1a of the name.
      stat.identity = 0xcbf29ce484222325u;
      for (const char *c = DECL_NAME(source) ? IDENTIFIER_POINTER(DECL_NAME(source)) : ""; *c; ++c) {
        stat.identity = (stat.identity ^ static_cast<unsigned char>(*c)) * 0x100000001b3u;
      }
    }
    stat.identity |= stat.identity ? 0 : 1;
    stat.is_public = TREE_PUBLIC(source);
    stat.everywhere = DECL_DECLARED_INLINE_P(source) || DECL_ARTIFICIAL(source) || DECL_COMDAT(source);
    if (is_cxx && DECL_LANG_SPECIFIC(source)) {
      stat.everywhere |= DECL_TEMPLATE_INSTANTIATION(source) != 0;
    }
    if (config.verify_identities) {
      if (!DECL_ASSEMBLER_NAME_SET_P(source)) {
        lang_hooks.set_decl_assembler_name(source);
      }
      if (DECL_ASSEMBLER_NAME_SET_P(source)) {
        stat.mangled = IDENTIFIER_POINTER(DECL_ASSEMBLER_NAME_RAW(source));
      }
    }
  }
  global_options.x_warn_abi = warn_abi_was;
  global_options.x_warn_noexcept_type = warn_noexcept_type_was;
  body_decls.clear();
}

void end_front_end()
{
  if (front_end_done) {
    return;
  }
  front_end_done = true;
  if (sampling) {
    collect_samples();
    sampling = 0;
#if defined(__linux__) && defined(__LP64__) && defined(SYS_timer_delete)
    syscall(SYS_timer_delete, sample_timer);
#endif
  }
  OwnTime own(Hook::Samples);
  note_instances();
  name_bodies();
  name_requests();
}

void on_ggc_marking(void *, void *)
{
  for (tree decl : body_decls) {
    gt_ggc_mx_tree_node(decl);
  }
  for (const RequestItem &item : request_items) {
    if (item.node) {
      gt_ggc_mx_tree_node(item.node);
    }
    for (tree argument : item.arguments) {
      if (argument) {
        gt_ggc_mx_tree_node(argument);
      }
    }
  }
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
struct FoundIn;
extern std::vector<FoundIn> include_file_dirs;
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
    include_file_dirs.emplace_back();
  }
  return inserted.first->second;
}

// Where the preprocessor found each file of include_files: the directory of
// the search path (-I, -isystem, the compiler's own, or the includer's for
// "..."), empty for the main file; and whether it is a system directory.
struct FoundIn
{
  bool known = false;
  std::string dir;
  bool system = false;
};
std::vector<FoundIn> include_file_dirs;

// The directories the preprocessor searches (-iquote, -I, -isystem, the
// compiler's own), in order, with whether each is a system directory: what
// files are told by, a file being of the deepest that has it. Seen by
// following the chain from where files were found.
std::vector<std::pair<std::string, bool>> search_path;
std::unordered_set<const cpp_dir *> search_seen;

void note_search_path(const cpp_dir *dir)
{
  for (; dir && search_seen.insert(dir).second; dir = dir->next) {
    if (dir->name && dir->len) {
      search_path.emplace_back(std::string(dir->name, dir->len), dir->sysp != 0);
    }
  }
}

// Of the file the preprocessor is entering.
void note_found_in(cpp_reader *reader, std::size_t file)
{
  FoundIn &found = include_file_dirs[file];
  if (found.known) {
    return;
  }
  cpp_buffer *buffer = cpp_get_buffer(reader);
  _cpp_file *f = buffer ? cpp_get_file(buffer) : nullptr;
#if GCCPLUGIN_VERSION_MAJOR >= 16
  cpp_dir *dir = f ? _cpp_get_file_dir(f) : nullptr;
#else
  cpp_dir *dir = f ? cpp_get_dir(f) : nullptr;
#endif
  if (!dir) {
    return;
  }
  found.known = true;
  found.dir.assign(dir->name ? dir->name : "", dir->name ? dir->len : 0);
  found.system = dir->sysp != 0;
  // That of a "..." include beside its includer is not on the path, but
  // what follows it is.
  note_search_path(dir->next);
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
    samples_were_lexing();
    if (map->reason == LC_ENTER) {
      std::size_t file = include_file(ORDINARY_MAP_FILE_NAME(map));
      note_found_in(reader, file);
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
  if (is_cxx && &walk_specializations && callbacks && callbacks->read_pch && callbacks->read_pch != on_read_pch) {
    previous_read_pch = callbacks->read_pch;
    callbacks->read_pch = on_read_pch;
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

// What a function was compiled to, before final writes it out: its
// instructions, and of each function inlined into it, the copies of its body
// and their instructions. An instruction's place in the source is in a scope
// (BLOCK); the outermost scope of an inlined body has the inlined function as
// its origin, also without debug information. A copy in a copy counts for
// both functions.
void count_code(function *fn)
{
  tree self = fn->decl;
  tree origin = DECL_ORIGIN(self);
  std::uint64_t insns = 0;
  std::unordered_set<tree> copies;
  std::unordered_map<tree, std::pair<std::uint64_t, std::uint64_t>> inlined;
  // The same, of the outermost inlined function only.
  std::unordered_set<tree> outer_copies;
  std::unordered_map<tree, std::pair<std::uint64_t, std::uint64_t>> outermost;
  std::vector<tree> credited;
  for (rtx_insn *insn = get_insns(); insn; insn = NEXT_INSN(insn)) {
    if (!NONDEBUG_INSN_P(insn)) {
      continue;
    }
    ++insns;
    credited.clear();
    tree outer = NULL_TREE;
    tree outer_block = NULL_TREE;
    for (tree b = LOCATION_BLOCK(INSN_LOCATION(insn)); b && TREE_CODE(b) == BLOCK; b = BLOCK_SUPERCONTEXT(b)) {
      tree of = BLOCK_ABSTRACT_ORIGIN(b);
      // An IPA clone's body is that of the function it is made from.
      if (!of || TREE_CODE(of) != FUNCTION_DECL || of == self || of == origin) {
        continue;
      }
      if (copies.insert(b).second) {
        inlined[of].first += 1;
      }
      outer = of;
      outer_block = b;
      // Once for each function, however deep it recurs.
      if (std::find(credited.begin(), credited.end(), of) == credited.end()) {
        credited.push_back(of);
        inlined[of].second += 1;
      }
    }
    if (outer) {
      if (outer_copies.insert(outer_block).second) {
        outermost[outer].first += 1;
      }
      outermost[outer].second += 1;
    }
  }
  FunctionStat &stat = function_stat(self);
  stat.insns += insns;
  for (const auto &e : outermost) {
    stat.inlined_into.push_back(FunctionStat::Inlined { DECL_UID(e.first), e.second.first, e.second.second });
  }
  for (const auto &e : inlined) {
    FunctionStat &of = function_stat(e.first);
    of.inlined_copies += e.second.first;
    of.inlined_insns += e.second.second;
    update_linkage(of, e.first);
  }
}

void on_pass_execution(void *gcc_data, void *)
{
  end_front_end();
  auto *pass = static_cast<opt_pass *>(gcc_data);
  if (cfun && cfun->decl && pass->name && std::strcmp(pass->name, "final") == 0) {
    OwnTime own(Hook::Code);
    count_code(cfun);
  }
  OwnTime own(Hook::PassStart);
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
  collect_samples();
  BodyKind kind = classify_body(decl);
  // Naming the requests can make the front end process more.
  bool requested = !front_end_done && (kind == BodyKind::Instance || kind == BodyKind::Other);
  long request = requested && is_cxx && &current_instantiation ? current_request(decl) : -1;
  body_stack.push_back(BodyFrame { uid, kind, own.compiler_time(), 0, request });
  bodies_open_now = static_cast<sig_atomic_t>(body_stack.size());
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
  collect_samples();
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
  function *fn = DECL_STRUCT_FUNCTION(decl);
  body.end_line = fn ? expand_location(fn->function_end_locus).line : 0;
  finished_bodies.insert(uid);
  // Looking up the name can make the front end process another body, which
  // takes none of the compiler's time.
  FunctionStat &stat = function_stat(decl);
  stat.has_body = true;
  stat.body = body;
  if (body.kind != BodyKind::Template) {
    body_decls.push_back(decl);
  }
  stat.request = body_stack[i].request;
  body_stack.resize(i);
  bodies_open_now = static_cast<sig_atomic_t>(body_stack.size());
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

void on_ggc_start(void *, void *)
{
  collect_samples();
  gc_start = now_ns();
}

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
  start_sampling();
}
void on_all_ipa_passes_start(void *, void *) { set_once(marks.ipa_start, now_ns()); }
void on_all_ipa_passes_end(void *, void *) { marks.ipa_end = now_ns(); }
// ALL_PASSES_START/END bracket the per-function pipeline of each function.
void on_all_passes_start(void *, void *) { set_once(marks.first_all_passes, now_ns()); }
void on_all_passes_end(void *, void *) { marks.last_all_passes_end = now_ns(); }
void on_finish_unit(void *, void *)
{
  end_front_end();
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
    char buf[20];
    char *end = buf + sizeof buf;
    char *at = end;
    do {
      *--at = static_cast<char>('0' + n % 10);
      n /= 10;
    } while (n);
    out_.append(at, static_cast<std::size_t>(end - at));
    return *this;
  }

  JsonWriter &value(std::int64_t n)
  {
    if (n >= 0) {
      return value(static_cast<std::uint64_t>(n));
    }
    char buf[32];
    std::snprintf(buf, sizeof buf, "%" PRIi64, n);
    value_prefix();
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
      // Most of a string needs no escape.
      const char *run = s;
      while (static_cast<unsigned char>(*s) >= 0x20 && *s != '"' && *s != '\\') {
        ++s;
      }
      out_.append(run, static_cast<std::size_t>(s - run));
      if (!*s) {
        break;
      }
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
// passes_ns, flags] with flags 1 = comdat, 2 = public, 4 = declared inline, 8 =
// compiled by every unit that uses it (of one with a body).
void write_functions(JsonWriter &w, std::unordered_map<unsigned, std::size_t> &row_of_uid)
{
  // The lists are parallel.
  std::vector<const FunctionStat *> functions;
  functions.reserve(function_stats.size());
  for (const auto &entry : function_stats) {
    row_of_uid.emplace(entry.first, functions.size());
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
    w.value((f.comdat ? 1 : 0) | (f.is_public ? 2 : 0) | (f.declared_inline ? 4 : 0) | (f.everywhere ? 8 : 0));
    w.end_array();
  }
  w.end_array();
  w.key("files").begin_array();
  for (const std::string &file : files) {
    w.value(file);
  }
  w.end_array();
  // Parallel to "list": what tells the function in the source apart, the same
  // in all units (of a constructor's or destructor's variants, the one they
  // are made from), null when not known; with verify-identities, also its
  // mangled name.
  w.key("identities").begin_array();
  for (const FunctionStat *stat : functions) {
    if (stat->identity) {
      w.value(stat->identity);
    } else {
      w.null();
    }
  }
  w.end_array();
  if (config.verify_identities) {
    w.key("mangled").begin_array();
    for (const FunctionStat *stat : functions) {
      if (stat->mangled.empty()) {
        w.null();
      } else {
        w.value(stat->mangled);
      }
    }
    w.end_array();
  }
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
  // Parallel to "list": how the function's body came to be processed, a row of
  // the record's "requests", -1 when no template is involved.
  w.key("requests").begin_array();
  for (const FunctionStat *stat : functions) {
    w.value(static_cast<std::int64_t>(stat->request));
  }
  w.end_array();
  // Parallel to "list": the front end's time in the function's body as [kind
  // (a BodyKind), 1 for a clone, inclusive ns, self ns, the line it ends at or
  // 0], null without one.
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
    w.value(f.body.end_line);
    w.end_array();
  }
  w.end_array();
  // Parallel to "list": [instructions it was compiled to, copies of its body
  // inlined into others, their instructions], null when all are 0.
  w.key("code").begin_array();
  for (const FunctionStat *stat : functions) {
    const FunctionStat &f = *stat;
    if (!f.insns && !f.inlined_copies) {
      w.null();
      continue;
    }
    w.begin_array().value(f.insns).value(f.inlined_copies).value(f.inlined_insns).end_array();
  }
  w.end_array();
  // Parallel to "list": of its instructions, those of each function inlined
  // into it, the outermost one an instruction is of, as [its row, copies,
  // instructions].
  w.key("inlined").begin_array();
  for (const FunctionStat *stat : functions) {
    w.begin_array();
    for (const FunctionStat::Inlined &e : stat->inlined_into) {
      auto row = row_of_uid.find(e.uid);
      if (row == row_of_uid.end()) {
        continue;
      }
      w.begin_array().value(static_cast<std::uint64_t>(row->second)).value(e.copies).value(e.insns).end_array();
    }
    w.end_array();
  }
  w.end_array();
  w.end_object();
}

// How templates came to be processed (see "Template requests"), null but in C++.
void write_requests(JsonWriter &w, const std::unordered_map<unsigned, std::size_t> &row_of_uid)
{
  w.key("requests");
  if (!is_cxx) {
    w.null();
    return;
  }
  std::vector<std::string> files;
  std::unordered_map<std::string, std::size_t> file_index;
  w.begin_object();
  // [kind (a RequestKind), row in "functions" or -1, name (of what has no row),
  // file index or -1, line, the arguments of a template that is matched, identity of a class or 0]
  w.key("items").begin_array();
  for (const RequestItem &item : request_items) {
    w.begin_array();
    w.value(static_cast<int>(item.kind));
    auto row = item.kind == RequestKind::Function ? row_of_uid.find(item.uid) : row_of_uid.end();
    w.value(row == row_of_uid.end() ? static_cast<std::int64_t>(-1) : static_cast<std::int64_t>(row->second));
    w.value(row == row_of_uid.end() ? item.name : std::string());
    if (item.file.empty()) {
      w.value(-1);
    } else {
      auto it = file_index.find(item.file);
      if (it == file_index.end()) {
        it = file_index.emplace(item.file, files.size()).first;
        files.push_back(item.file);
      }
      w.value(static_cast<std::uint64_t>(it->second));
    }
    w.value(item.line);
    w.value(item.arguments_name);
    w.value(item.identity);
    w.end_array();
  }
  w.end_array();
  w.key("files").begin_array();
  for (const std::string &file : files) {
    w.value(file);
  }
  w.end_array();
  // [parent or -1, item, CPU ns of the samples here, how many they are, the same
  // of those taken while no function body was being processed], parents first
  w.key("nodes").begin_array();
  for (const Request &r : requests) {
    w.begin_array();
    w.value(static_cast<std::int64_t>(r.parent));
    w.value(static_cast<std::uint64_t>(r.item));
    w.value(r.cpu_ns);
    w.value(r.samples);
    w.value(r.outside_ns);
    w.value(r.outside_samples);
    w.end_array();
  }
  w.end_array();
  // Templates of classes: [name, file, line].
  w.key("class_templates").begin_array();
  for (const ClassTemplate &t : class_templates) {
    w.begin_array().value(t.name).value(t.file).value(t.line).end_array();
  }
  w.end_array();
  // The classes GCC instantiated in this unit: [index into "class_templates", identity].
  w.key("classes").begin_array();
  for (const ClassInstance &c : class_instances) {
    w.begin_array().value(static_cast<std::uint64_t>(c.of)).value(c.identity).end_array();
  }
  w.end_array();
  // Items that are variables GCC instantiated in this unit.
  w.key("instances").begin_array();
  for (std::size_t item : request_instances) {
    w.value(static_cast<std::uint64_t>(item));
  }
  w.end_array();
  w.field("samples", samples_taken);
  w.field("lexing_ns", samples_lexing_ns);
  w.field("lost_ns", samples_lost_ns);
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
  for (std::size_t i = 0; i < include_files.size(); ++i) {
    const std::string &file = include_files[i];
    struct stat st;
    w.begin_object();
    w.field("path", file);
    // Where the preprocessor found it: the directory searched ("" of the
    // main file), and whether that is a system directory.
    if (include_file_dirs[i].known) {
      w.field("found_in", include_file_dirs[i].dir);
      w.key("system").value(include_file_dirs[i].system);
    }
    w.key("bytes");
    if (stat(file.c_str(), &st) == 0) {
      w.value(static_cast<std::uint64_t>(st.st_size));
    } else {
      w.null();
    }
    w.end_object();
  }
  w.end_array();
  // [directory, 1 for a system directory]: what the preprocessor searched,
  // as far as it was seen to.
  w.key("search_path").begin_array();
  for (const auto &dir : search_path) {
    w.begin_array().value(dir.first).value(dir.second ? 1 : 0).end_array();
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
  end_front_end();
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

  std::unordered_map<unsigned, std::size_t> row_of_uid;
  write_functions(w, row_of_uid);
  write_requests(w, row_of_uid);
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
    } else if (std::strcmp(arg.key, "sampling") == 0 && arg.value
      && (std::strcmp(arg.value, "0") == 0 || std::strcmp(arg.value, "1") == 0)) {
      config.sampling = arg.value[0] == '1';
    } else if (std::strcmp(arg.key, "verify-identities") == 0 && arg.value && std::strcmp(arg.value, "1") == 0) {
      config.verify_identities = true;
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
  register_callback(name, PLUGIN_GGC_MARKING, on_ggc_marking, nullptr);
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
