{ lib, ... }:

with lib;

{
  options.services.automergeGate = {
    enable = mkEnableOption "the automerge gate: fast-forward merges Lane A PRs and reverts Lane A commits on request";

    mode = mkOption {
      type = types.enum [
        "dry-run"
        "enforce"
      ];
      default = "dry-run";
      description = ''
        "dry-run": classify open PRs, check CI, and log and count each
        decision without pushing anything. Needs no secrets.
        "enforce": push the decisions with the bot signing key and token.
        Requires the one-time bootstrap in design.md.
      '';
    };

    forgejoUrl = mkOption {
      type = types.str;
      example = "https://forgejo.example.internal";
      description = "Forgejo base URL for both the API and git fetch/push.";
    };

    repo = mkOption {
      type = types.str;
      example = "owner/dotfiles";
      description = "owner/repo whose PRs the gate merges.";
    };

    baseBranch = mkOption {
      type = types.str;
      example = "main";
      description = "Protected branch the gate fast-forwards and reverts on.";
    };

    requiredContexts = mkOption {
      type = types.nonEmptyListOf types.str;
      example = [ "Verify / Syntax + Structure + Build (push)" ];
      description = "Commit status contexts that must each report success on the exact PR head SHA.";
    };

    botEmail = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "Committer email of the automerge-bot Forgejo account. Required in enforce mode.";
    };

    interval = mkOption {
      type = types.ints.positive;
      default = 300;
      description = "Seconds between gate runs. Each run merges at most one PR.";
    };

    llmHook = mkOption {
      type = types.nullOr types.path;
      default = null;
      description = ''
        Executable run on Lane A results with the changed paths on stdin.
        The PR stays Lane A only if it exits 0 and prints exactly "A";
        any other result escalates to Lane B. It can never downgrade
        Lane B to Lane A.
      '';
    };
  };
}
