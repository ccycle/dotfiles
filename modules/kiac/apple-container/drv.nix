{ pkgs, inputs }:
pkgs.runCommand "apple-container-pinned-version" { nativeBuildInputs = [ pkgs.xar ]; } ''
  xar -xf ${inputs.apple-container-pkg} PackageInfo
  grep '<pkg-info' PackageInfo | grep -o ' version="[^"]*"' | head -1 | cut -d'"' -f2 | tr -d '\n' > $out
  test -s $out
''
