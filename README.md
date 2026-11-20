# gnumonic

Measure GCC builds and find what makes them slow: which translation units,
which compiler phases and optimization passes, and how much memory they use.

```sh
gnumonic make -j8
gnumonic cmake --build build
```

Every GCC compiler process the build starts loads a measurement plugin, which
writes one record per process into a session directory
(`.gnumonic/<timestamp>-<pid>/` by default). The build itself runs unchanged:
same output, environment, signals and exit status.

> Status: early development. Builds can be measured; reports are not
> implemented yet.

Options:

- `--out DIR`: session directory to create
- `--timevars auto|on|off`: collect GCC's `-ftime-report` data. `auto` (the
  default) enables it from GCC 15, where it is cheap; with GCC 14 and earlier
  it roughly doubles compile times
- `--compiler PATH`: a compiler driver the build uses that is neither on `PATH`
  nor recorded in a `CMakeCache.txt`

Requirements: Linux with glibc, GCC 11 or later with its plugin headers (e.g.
`gcc-13-plugin-dev` on Debian/Ubuntu). The plugin is built for each GCC on
first use (`gnumonic setup` does it ahead of time).

## Development

```sh
cargo build
cargo run -- doctor               # show detected GCC installations
cargo run -- setup                # build the plugin for every GCC on PATH
cargo test                        # unit tests + plugin end-to-end tests (g++)
scripts/build-gcc.sh 14.3.0       # build an isolated GCC into ./toolchains
```

The end-to-end tests run against the C++ drivers listed in
`GNUMONIC_TEST_COMPILERS` (':'-separated, default `g++`); set
`GNUMONIC_TEST_REQUIRE=1` to fail instead of skipping a compiler without plugin
headers:

```sh
GNUMONIC_TEST_COMPILERS=/usr/bin/g++-13:$PWD/toolchains/gcc-14.3.0/bin/g++ cargo test
```

## License

Apache-2.0. See [LICENSE](LICENSE).
