{
  rustPlatform,
  makeWrapper,
  herdrPackage,
  git,
  fzf,
  libiconv,
  lib,
  stdenv,
}:

rustPlatform.buildRustPackage {
  pname = "herdr-attachments";
  version = "0.1.0";

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
    ];
  };
  postUnpack = "cp -r ${../pr-state} pr-state";

  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ makeWrapper ];
  buildInputs = lib.optionals stdenv.isDarwin [ libiconv ];
  nativeCheckInputs = [ git ];

  postInstall = ''
    wrapProgram $out/bin/herdr-attachments \
      --suffix PATH : ${
        lib.makeBinPath [
          herdrPackage
          git
          fzf
        ]
      }
  '';
}
