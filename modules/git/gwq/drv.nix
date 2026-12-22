{ buildGo127Module, src }:
buildGo127Module {
  pname = "gwq";
  version = "master";
  inherit src;
  # If a flake.lock bump breaks this with a hash mismatch or "inconsistent
  # vendoring", see the update-vendor-hash skill.
  vendorHash = "sha256-hA73xU1pa10rcf7AAAdgwn3r3TACXgC5/JaVCmcnodw=";
  doCheck = false;
}
