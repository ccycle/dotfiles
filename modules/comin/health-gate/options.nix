{ lib, ... }:

with lib;

{
  options.services.comin.healthGate = {
    enable = mkEnableOption "a post-deploy health gate that soaks each new system generation against local Prometheus and rolls back to the last known-good generation when it regresses";

    mode = mkOption {
      type = types.enum [
        "dry-run"
        "enforce"
      ];
      description = ''
        `dry-run` logs the rollback decision and exports metrics without
        rolling back; `enforce` runs `darwin-rebuild --switch-generation`
        to the last known-good generation.
      '';
    };

    soakSeconds = mkOption {
      type = types.ints.positive;
      description = ''
        Seconds after a new generation's profile link appears before the gate
        judges it. Longer than the longest `for:` of the critical alerts it
        should wait for.
      '';
    };

    onRollbackCommand = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = ''
        Shell command run as root after a successful rollback in enforce mode.
        It gets COMIN_HEALTH_GATE_FAILED_GENERATION, _FAILED_PATH,
        _FAILED_REVISION (the commit), _ROLLBACK_GENERATION, and _REASONS
        (one failing series per line). Its failure is logged and ignored.
      '';
    };
  };
}
