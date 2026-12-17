# Build Tools Design

## Local Compiler Is Apple Clang

The home profile intentionally installs no C compiler. `cc`, `c++`, `gcc`, and
`g++` resolve to the Apple clang in `/usr/bin`, which finds the macOS SDK
headers and libraries (including zlib and libiconv) without search-path
environment variables. The Nix gcc wrapper does not search the SDK, so using
it as the local default required global `LIBRARY_PATH` and `C_INCLUDE_PATH`.
Those variables reached every process, and long-lived shells kept the values
they started with because `hm-session-vars.sh` is sourced once. Removing the
compiler from the profile removes that global state.

## Reproducibility Lives in Project Recipes

This module does not provide a reproducible global toolchain. A build that
needs pinned compilers or native libraries declares them in its own Nix
derivation or devShell: `buildInputs = [ zlib libiconv pkg-config ]` for a
stdenv build, `rustPlatform.buildRustPackage` or crane for Rust, and
`callCabal2nix` or `ghcWithPackages` for Haskell. `nix develop` confines those
inputs to one shell, and `nix build` uses the sandboxed stdenv. The dependency
set stays explicit and machine-independent instead of ambient.

[The rust module](../rust/home.nix) therefore installs rustup only. rustc
links through `cc` from PATH, which is Apple clang and needs no extra search
paths.

## GNU GCC On Demand

A project that needs GNU gcc behavior runs inside `nix shell nixpkgs#gcc` or
its own recipe rather than receiving it from the home profile. `cmake`,
`pkg-config`, and `protoc` remain installed because they do not supply a
compiler.

## GHC Does Not Use PATH cc

GHC invokes the C compiler recorded in its own settings, not `cc` on PATH, so
Apple clang does not supply search paths to a non-Nix GHC. Cabal projects get
zlib and other C dependencies from a Nix Haskell recipe, not from
[the cabal module](../haskell/cabal/home.nix).
