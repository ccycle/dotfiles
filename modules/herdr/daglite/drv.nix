{
  rustPlatform,
  makeWrapper,
  herdrPackage,
  fzf,
  libiconv,
  lib,
  stdenv,
}:

rustPlatform.buildRustPackage {
  pname = "daglite";
  version = "0.1.0";

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
      ./core/Cargo.toml
      ./core/src
      ./tests
      ./config.toml
    ];
  };
  postUnpack = ''
    cp -r ${../pr-state} pr-state
    install -D ${../attachments/config.toml} attachments/config.toml
  '';

  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ makeWrapper ];
  buildInputs = lib.optionals stdenv.isDarwin [ libiconv ];

  postInstall = ''
    wrapProgram $out/bin/daglite \
      --suffix PATH : ${
        lib.makeBinPath [
          herdrPackage
          fzf
        ]
      }
    ln -s daglite $out/bin/herdr-graph
  '';
}
