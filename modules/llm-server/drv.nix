{ pkgs, lib }:

# Upstream's signed macOS app bundle for oMLX: includes the self-contained
# Python/MLX runtime (venvstacks) and compiled Metal custom kernels that cannot
# be built inside the pure Nix sandbox without full Xcode.
pkgs.stdenvNoCC.mkDerivation rec {
  pname = "omlx";
  version = "0.8.9";
  src = pkgs.fetchurl {
    url = "https://github.com/jundot/omlx/releases/download/v${version}/oMLX-${version}-macos26-27.dmg";
    sha256 = "a8d48a76ebf0253cea0bbca61ebe8d3c39af0c19877b63ffca7676080a6264f9";
  };

  nativeBuildInputs = [ pkgs._7zz ];

  unpackPhase = ''
    7zz x -snld -sns- "$src" >/dev/null
  '';

  installPhase = ''
        mkdir -p "$out/Applications" "$out/bin"
        cp -R oMLX.app "$out/Applications/oMLX.app"
        cat > "$out/bin/omlx" <<WRAPPER
    #!/bin/sh
    exec "$out/Applications/oMLX.app/Contents/MacOS/omlx-cli" "\$@"
    WRAPPER
        chmod +x "$out/bin/omlx"
  '';

  # oMLX.app is upstream-signed and notarized; fixup rewrites would break the
  # code signature.
  dontFixup = true;
  meta.platforms = lib.platforms.darwin;
}
