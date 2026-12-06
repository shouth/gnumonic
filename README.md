# gnumonic

Find what makes a GCC build slow.

gnumonic runs your build with a measurement plugin in every GCC compiler
process, then reports where the time went: which translation units, compiler
phases and optimization passes, and which functions, templates and headers
cost the most. The build itself runs unchanged.

> Status: early development.

<img alt="The HTML report's overview: when each compiler ran, and what compile time went to" src="docs/images/overview.png">

## Installation

Download `gnumonic-v<version>-x86_64-unknown-linux-musl.tar.gz` from the
[releases](https://github.com/shouth/gnumonic/releases) and put the `gnumonic`
binary in it on your `PATH`.

It needs Linux with glibc, and GCC 11 or later with its plugin headers:

| | |
|---|---|
| Debian, Ubuntu | `gcc-13-plugin-dev` (for GCC 13) |
| Fedora, RHEL | `gcc-plugin-devel` |

`gnumonic doctor` shows the GCC installations it finds and whether they can be
measured.

## Usage

Put `gnumonic` in front of your build command:

```sh
gnumonic make -j8
gnumonic cmake --build build
```

Then look at the results:

```sh
gnumonic report             # a summary in the terminal
gnumonic serve              # the HTML report to explore, at the address it prints
gnumonic report --html      # the same in one file, to open, send or keep
```

The file is for reading in a browser alone: the overview of the build, and
the largest rows of each list. `gnumonic serve` shows all, with a page for
each unit, header, function, template and file.

Measurements are kept in `.gnumonic/` in the current directory. To report on
part of a build, such as your own sources without their dependencies, name its
paths:

```sh
gnumonic serve --scope src --except src/third_party
```

To ask questions of your own, or to let a coding agent ask them, query the
measurements with SQL:

```sh
gnumonic query "select name, own_ns, units from function_cost order by own_ns desc limit 10"
gnumonic schema             # the tables and views, and what each column is
```

The tables are Parquet files in the session's `db/` directory, which DuckDB,
pandas and polars read as well.

`gnumonic --help` lists every command and option.

The HTML report shows how the project's headers get into its units, and which
include paths a header comes in by:

<img alt="The include map, with the paths through one header lit" src="docs/images/includes.png">

and the project's sources as the build read them, with what each line took,
down to the template instances a line requests and their optimization:

<img alt="A header's source, with a line that requests template instances selected" src="docs/images/source.png">

The screenshots are of a build of
[BehaviorTree.CPP](https://github.com/BehaviorTree/BehaviorTree.CPP).

## Development

`cargo build --release` builds the CLI with the GCC plugin and the HTML
report's page (`web/`, with npm); `cargo test --release` runs the tests,
which measure builds with the GCC on the `PATH`.

To work on the page, run `npm run dev` in `web/`. It serves the page with
Vite and the data with `gnumonic serve` of this repository. The first time,
it measures a build of [BehaviorTree.CPP](https://github.com/BehaviorTree/BehaviorTree.CPP)
4.6.2 into `web/dev-data/` (about a minute; needs git, CMake and the
network); `npm run dev:data` measures it again. To look at another session,
set `GNUMONIC_SESSION` to its directory; `GNUMONIC_BAKED=1` shows the
report in one file instead, as `gnumonic report --html` writes it.

## License

Apache-2.0. See [LICENSE](LICENSE).
