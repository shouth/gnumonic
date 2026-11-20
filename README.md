# gnumonic

Measure GCC builds and find what makes them slow: which translation units,
which compiler phases and optimization passes, and how much memory they use.

```sh
gnumonic make -j8
gnumonic cmake --build build
```

> Status: early development. Measurement is not functional yet.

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
