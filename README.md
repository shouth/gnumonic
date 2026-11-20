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
tests/smoke-plugin.sh g++-13      # plugin builds, loads, and keeps objects identical
scripts/build-gcc.sh 14.3.0       # build an isolated GCC into ./toolchains
```

## License

Apache-2.0. See [LICENSE](LICENSE).
