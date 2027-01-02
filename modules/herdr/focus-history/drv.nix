{
  rustPlatform,
  makeWrapper,
  herdrPackage,
  lib,
}:

rustPlatform.buildRustPackage {
  pname = "herdr-focus-history";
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

  nativeBuildInputs = [ makeWrapper ];

  postInstall = ''
    wrapProgram $out/bin/herdr-focus-history --prefix PATH : ${lib.makeBinPath [ herdrPackage ]}
  '';
}
