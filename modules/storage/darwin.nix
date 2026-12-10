{ config, lib, ... }:

let
  hostVolumeCommands = import ../../utils/hostVolumeCommands.nix lib;
  knownHostVolumeAccess = {
    data-dir-size = "du of each dataDir fails with `Operation not permitted` (/var/log/data-dir-size.log), so those services have no data_dir_size_bytes series.";
    forgejo-compose = "cp of the Caddy CA cert into FORGEJO_DATA_DIR fails with `Operation not permitted` (/var/log/forgejo.log), so the container keeps a stale caddy-ca.crt.";
    forgejo-mirror-bootstrap = "git config on the mirror repo's config fails with `Operation not permitted` (/var/log/forgejo-mirror-bootstrap.log), so remote_mirror fetch refspecs are never removed.";
  };
  jobAssertions =
    kind: jobs:
    lib.mapAttrsToList (
      name: job:
      let
        found = hostVolumeCommands job.script;
      in
      {
        assertion = knownHostVolumeAccess ? ${name} || found == [ ];
        message = ''
          ${kind}.${name} touches an external /Volumes path on the host:
            ${lib.concatStringsSep "\n  " found}
          macOS TCC (Removable Volumes) answers `Operation not permitted` to root daemons and gui-domain agents alike, so this fails on deploy.
          Run it in an OrbStack container with the path bind-mounted (`docker run -v <path>:<path>` or a compose bind mount; docker creates a missing bind source), and hand paths to compose only as exported environment variables.
          See modules/restic-backup/design.md ("Why This Structure").'';
      }
    ) jobs;
in
{
  imports = [
    ./options.nix
  ];

  assertions =
    jobAssertions "launchd.daemons" config.launchd.daemons
    ++ jobAssertions "launchd.user.agents" config.launchd.user.agents;
}
