# gnumonic

Measure GCC builds and find what makes them slow: which translation units,
which compiler phases and optimization passes, and how much memory they use.

```sh
gnumonic make -j8
gnumonic cmake --build build
```

Every GCC compiler process the build starts loads a measurement plugin, which
writes one record per process into a session directory
(`.gnumonic/<timestamp>-<pid>/` by default). After the build the records are
compressed (for 300 C++ units that use templates heavily, around 250 MB in a few
seconds). The build itself runs unchanged: same
output, environment, signals and exit status.

Everything gnumonic writes is in `.gnumonic` in the directory it is run in: the
sessions, and the plugins and the preload library in `cache`. Set
`GNUMONIC_CACHE_DIR` to keep those elsewhere, to share them between directories.

`gnumonic report` shows the build as a whole, the slowest translation units (with
their share of the build's wall time, accounting for parallel compiles), compile
time by phase, GCC's timevars where available, optimization passes, functions,
templates and included headers, as the HTML report lists them. `--brief` shows an overview. What CMake compiles to find out about the
compiler and the system is counted but not included (`--configure-checks`
includes it).
`gnumonic export --out DIR` writes the data as CSV tables (units, functions,
the time of each pass on each function, how templates came to be processed with
the front end's samples in each, the classes units instantiated, includes and every
#include directive, passes, garbage collections, gnumonic's own time, timevars) for
DuckDB, pandas or SQLite,
with `configure_check` for such units.

`gnumonic report --html` writes an HTML report (the directory `report` in the
session directory; open its `index.html`) to explore the same data, reading
what each page shows as it is opened; with `--standalone` it is one
self-contained file (`report.html`), to send or keep as one:
when each compiler ran, what compile time went to, how the project's headers
get into its units, and lists of units, functions, templates, headers and passes with
a page for each. Functions are those whose bodies some unit processes or that some
unit optimizes, told apart by what declares them (scope, name, template arguments
and parameter types; also of those that no unit emits): single ones, of templates
their instances with arguments. Their time is that of the front end in
their bodies and of optimization (measured), and with what they request first
(the instances their lines or they need, estimated); where they came to be
processed is told too. The page of a function, a template, a header or a pass has
its time in each unit. Functions can also be listed by the instructions GCC compiled
them to and those inlining copied of them into others; a function's page tells what
its code is made of (what was inlined into it, which its optimization took the time
of) and where it was inlined. Lists can be filtered by where the preprocessor found
the files their rows are of: the directories the build searches (`-I`, `-isystem`,
the compiler's own), down to directories and files in them; the search, order and
filter are kept in the page's URL. Bars that are hatched are times that overlap, and do not
add up. Templates are listed with what they
request: what their instances need others for, as GCC tells it in errors ("required
from here"), down from each instance and up to the places in the source it starts at.
Their times are estimates (≈), of samples of the front end taken every millisecond of
wall time; those with few samples are left out. Which instances there are, and in which
units, is known exactly. A unit's front end is by the files it is for: the bodies of
the functions defined in each, what it declares, and what the lines in its functions
request, with what is written on those lines (as long as the files did not change
since the build); the headers from outside of the project are together there. How
those come in, and what bringing in a header costs, is on the Headers tab: its time is
that of the front end for the header and all it includes (reading them and the same
work for them). What several templates request is in the time of
each, and GCC tells only the first to need an instance. It needs a browser with
`DecompressionStream` (any current one) and loads nothing from the network.
The session keeps every measurement; the report embeds as much as `--limit`
allows (`--limit 20` keeps up to 20 items per parent in every list, `--limit
all` everything, `--limit function-passes=all` one list), counting what it
leaves out, and says how large the file is.

`--out FILE` writes a report of either kind elsewhere. They are of the latest
session in `.gnumonic`, or that of `--session DIR`.

The reports show measured data only; they do not judge or advise.

> Status: early development.

### A part of a build

A build can compile much that is not of interest (dependencies, generated code).
Everything is recorded; reports can be of a part of it:

```sh
gnumonic sources                        # where the sources are, and what compiling them took
gnumonic sources src/my_pkg             # further down
gnumonic report src/my_pkg --html
gnumonic report src --exclude src/third_party
```

A report of paths has the units whose source is one of the files or in one of the
directories, with all their time, also that in headers and templates from
elsewhere. These paths are the project, then: headers that are not in them (in
`install/`, say) are from outside. What runs at once (parallelism, memory, the share
of the build's wall time) is told of all compilers. Only the units of the report are
read as a whole, which makes it quicker and smaller.

Only where the sources are counts, with one exception: the precompiled headers that
units of the report name with `-include` (as CMake does) are in it, too, wherever they
are made. Sources that a build makes (generated code, unity sources) are in the
report with their directory as another path (`gnumonic report src/my_pkg
build/my_pkg`). A build directory in the project (`my_pkg/build`) is left out with
`--exclude my_pkg/build`. `gnumonic export` takes the same paths.

## Installation

Download `gnumonic-v<version>-x86_64-unknown-linux-musl.tar.gz` from the
[releases](https://github.com/shouth/gnumonic/releases) and put the `gnumonic` in
it on `PATH`. It is one static binary.

It needs Linux with glibc, and GCC 11 or later with its plugin headers:

| | |
|---|---|
| Debian, Ubuntu | `gcc-13-plugin-dev` (for GCC 13) |
| Fedora, RHEL | `gcc-plugin-devel`, or `gcc-toolset-13-gcc-plugin-devel` |

The plugin is built for each GCC, and the preload library for the system, on first
use in a directory, which takes a few seconds (`gnumonic setup` does it ahead of
time).

Options:

- `--out DIR`: session directory to create
- `--timevars auto|on|off`: collect GCC's `-ftime-report` data. `auto` (the
  default) enables it from GCC 15, where it is cheap; with GCC 14 and earlier
  it roughly doubles compile times
- `--no-sampling`: do not sample the C++ front end, which a timer's signal
  (`SIGPROF`) interrupts in the compiler for it
- `--compiler PATH`: a compiler driver the build uses that is neither on `PATH`
  nor recorded in a `CMakeCache.txt`

## Limitations

gnumonic injects its plugin through `LD_PRELOAD` into the GCC driver, so:

- Compilers whose driver is statically linked or not built against glibc
  (e.g. musl-based toolchains) are not measured.
- Builds that do not pass the environment on to the compiler (Bazel actions,
  Nix builds, `sudo`, `env -i`, builds inside `docker run`) are not measured.
  The build still runs normally.
- Programs of another ABI started during the build (e.g. 32-bit binaries)
  make the dynamic loader print a "wrong ELF class" warning for the preload
  library; they still run normally.
- With ccache (as a CMake compiler launcher or through its masquerade links),
  units served from the cache are not compiled and therefore not measured; the
  report says so. Use `CCACHE_DISABLE=1` to measure every unit. Units that are
  compiled are cached under the same keys, with the same objects, as without
  gnumonic.
- Objects are the same as without gnumonic, also with options that make GCC
  write its command line into them (`-g`, `-frecord-gcc-switches`, `-flto`).
  Where GCC lists the plugins it loaded, gnumonic's is listed: in the comments of
  `-fverbose-asm` and in SARIF diagnostics (where newer GCCs also list the
  plugin's options).
- Where the path of the preload library has a space, a colon or a dollar sign,
  which `LD_PRELOAD` cannot hold, the build gets it through a link in a temporary
  directory (`$XDG_RUNTIME_DIR` or `/tmp`), which is removed when it ends.
- A compilation that `-Wfatal-errors` stops leaves no record.
- AddressSanitizer refuses to run when another library is preloaded first, so
  gnumonic adds `verify_asan_link_order=0` to `ASAN_OPTIONS` (other options are
  kept, and an explicit setting is respected).

## Development

```sh
cargo build                       # with the HTML report's page (needs Node.js)
cargo run -- doctor               # show detected GCC installations
cargo run -- setup                # build the plugin for every GCC on PATH
cargo test                        # unit tests + plugin end-to-end tests (g++)
scripts/build-gcc.sh 14.3.0       # build an isolated GCC into ./toolchains
scripts/package.sh                # build what a release has (musl target)
```

The HTML report's page is in `web/`; building the CLI builds it and embeds it.
`npm run dev` there serves it with the data of the report
`web/dev-data/report.html` (or the report, a file or a directory, in
`GNUMONIC_REPORT`).

The end-to-end tests run against the C++ drivers listed in
`GNUMONIC_TEST_COMPILERS` (':'-separated, default `g++`), and check the HTML
report's numbers against the text report's (with Node.js 22.18 or later). Set
`GNUMONIC_TEST_REQUIRE=1` to fail instead of skipping a compiler without plugin
headers, and `GNUMONIC_TEST_BINARY` to test another binary than cargo's:

```sh
GNUMONIC_TEST_COMPILERS=/usr/bin/g++-13:$PWD/toolchains/gcc-14.3.0/bin/g++ cargo test
```

A tag `v<version>` (as in `Cargo.toml`) makes a draft of a release, with what
`scripts/package.sh` builds after it was tested on old and new systems
(`.github/workflows/release.yml`).

## License

Apache-2.0. See [LICENSE](LICENSE).
