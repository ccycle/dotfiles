{
  rustPlatform,
  git,
  libiconv,
  lib,
  stdenv,
}:

rustPlatform.buildRustPackage {
  pname = "herdr-gemini-mcp";
  version = "0.1.0";

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
    ];
  };

  cargoLock.lockFile = ./Cargo.lock;

  buildInputs = lib.optionals stdenv.isDarwin [ libiconv ];
  nativeCheckInputs = [ git ];
  checkFlags = [
    "--skip"
    "sandbox_"
  ];
}
