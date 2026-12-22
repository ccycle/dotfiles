{ buildGo127Module, src }:
buildGo127Module {
  pname = "gcx";
  version = "master";
  inherit src;
  # If a flake.lock bump breaks this with a hash mismatch or "inconsistent
  # vendoring", see the update-vendor-hash skill.
  vendorHash = "sha256-7qrfL4YBasyyj0xoRZ2yK9DqnQnTAE5P0dkKZ7gNol4=";
  subPackages = [ "cmd/gcx" ];
  doCheck = false;
}
