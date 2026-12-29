{
  config,
  lib,
  pkgs,
  ...
}:

with lib;

let
  cfg = config.services.llm-server;
  catalog = builtins.fromJSON (builtins.readFile ./catalog.json);
  waitForMount = import ../../utils/waitForMount.nix;
  omlx = import ./drv.nix { inherit pkgs lib; };

  # oMLX discovers each subdirectory of --model-dir as a model whose ID is
  # the directory name. Download every catalog model from Hugging Face into
  # <modelsDir>/<id> and mark completion with .complete so interrupted pulls
  # resume cleanly on launchd retry.
  provisionModel =
    id: m:
    let
      repo = m.source.huggingface;
      dest = "${cfg.modelsDir}/${id}";
    in
    ''
      if [ ! -f "${dest}/.complete" ]; then
        echo "Downloading ${repo} into ${dest}..."
        mkdir -p "${dest}"
        ${pkgs.curl}/bin/curl -fsSL "https://huggingface.co/api/models/${repo}" \
          | ${pkgs.jq}/bin/jq -r '.siblings[].rfilename' \
          | while IFS= read -r f; do
              mkdir -p "${dest}/$(dirname "$f")"
              ${pkgs.curl}/bin/curl -fL --retry 5 -C - -o "${dest}/$f" \
                "https://huggingface.co/${repo}/resolve/main/$f"
            done
        touch "${dest}/.complete"
        changed=1
      fi
    '';
in
{
  options.services.llm-server = {
    enable = mkEnableOption "LLM server (oMLX on Apple Silicon)";

    port = mkOption {
      type = types.port;
      default = 8000;
    };

    modelsDir = mkOption {
      type = types.str;
      default = "/var/lib/llm-server/models";
    };

    mountPoint = mkOption {
      type = types.str;
      default = "";
    };

    basePath = mkOption {
      type = types.str;
      description = "Writable base directory for oMLX runtime state and settings.json (--base-path).";
    };

    kvCacheDir = mkOption {
      type = types.str;
      description = "Directory for oMLX's paged SSD KV cache (--paged-ssd-cache-dir), kept apart from modelsDir.";
    };

    kvCacheDiskSize = mkOption {
      type = types.strMatching "[0-9]+(MB|GB)";
      description = "Size cap of the paged SSD KV cache (--paged-ssd-cache-max-size), e.g. \"64GB\".";
    };

    hotCacheMaxSize = mkOption {
      type = types.strMatching "[0-9]+(MB|GB)";
      default = "8GB";
      description = "Maximum in-memory hot KV cache size (--hot-cache-max-size), e.g. \"8GB\".";
    };

    memoryGuard = mkOption {
      type = types.enum [
        "off"
        "safe"
        "balanced"
        "aggressive"
      ];
      default = "safe";
      description = "oMLX memory guard tier (--memory-guard).";
    };
  };

  config = mkIf cfg.enable {
    networking.loopbackPorts = {
      llm-server = cfg.port;
    };

    environment.systemPackages = [ omlx ];

    services.caddy.portalEntries = [
      {
        name = "LLM Server";
        url = "https://llm.${config.networking.hostName}.internal";
        descriptionJa = "ローカル LLM 推論サーバー (oMLX)";
        descriptionEn = "Local LLM Inference Server (oMLX)";
        logoSvg = builtins.readFile ./llm-server-logo.svg;
        alwaysOn = true;
      }
    ];

    environment.etc."caddy/sites/llm-server.caddy".text = ''
      http://llm.${config.networking.hostName}.internal, https://llm.${config.networking.hostName}.internal {
        import internal_tls
        redir / /admin
        reverse_proxy 127.0.0.1:${toString cfg.port} {
          header_up Host {upstream_hostport}
        }
      }
    '';

    launchd.user.agents.llm-server = {
      serviceConfig = {
        KeepAlive = true;
        RunAtLoad = true;
        StandardOutPath = "/var/tmp/llm-server.log";
        StandardErrorPath = "/var/tmp/llm-server.log";
      };
      script = ''
        ${optionalString (cfg.mountPoint != "") (waitForMount cfg.mountPoint)}

        mkdir -p "${cfg.modelsDir}" "${cfg.basePath}" "${cfg.kvCacheDir}"

        exec ${omlx}/bin/omlx serve \
          --host 127.0.0.1 \
          --port ${toString cfg.port} \
          --model-dir "${cfg.modelsDir}" \
          --no-hf-cache \
          --base-path "${cfg.basePath}" \
          --paged-ssd-cache-dir "${cfg.kvCacheDir}" \
          --paged-ssd-cache-max-size "${cfg.kvCacheDiskSize}" \
          --hot-cache-max-size "${cfg.hotCacheMaxSize}" \
          --memory-guard "${cfg.memoryGuard}"
      '';
    };

    # Separate one-shot agent so multi-GB model downloads never block the
    # inference server. Exiting non-zero makes launchd retry; a clean exit
    # means every catalog model is present.
    launchd.user.agents.llm-server-models = {
      serviceConfig = {
        KeepAlive.SuccessfulExit = false;
        RunAtLoad = true;
        StandardOutPath = "/var/tmp/llm-server-models.log";
        StandardErrorPath = "/var/tmp/llm-server-models.log";
      };
      path = [
        pkgs.coreutils
      ];
      script = ''
        set -euo pipefail
        mkdir -p "${cfg.modelsDir}"

        changed=0
        ${concatStringsSep "\n" (mapAttrsToList provisionModel catalog.models)}

        # Prune uncataloged model directories provisioned by this agent
        # (scoped to direct subdirectories carrying a .complete marker so
        # manually placed or in-progress directories are left untouched).
        for dir in "${cfg.modelsDir}"/*; do
          [ -d "$dir" ] && [ ! -L "$dir" ] && [ -f "$dir/.complete" ] || continue
          name="$(basename "$dir")"
          keep=0
          for id in ${concatStringsSep " " (map escapeShellArg (attrNames catalog.models))}; do
            if [ "$name" = "$id" ]; then
              keep=1
              break
            fi
          done
          if [ "$keep" -eq 0 ]; then
            echo "Pruning uncataloged model: $name..."
            rm -rf -- "$dir"
            changed=1
          fi
        done
        echo "All catalog models synced."

        # oMLX scans --model-dir only on startup, so kickstart llm-server when
        # models were downloaded/pruned or when the running server has not yet
        # discovered every catalog model.
        needs_reload="$changed"
        if [ "$needs_reload" -eq 0 ] && models_json="$(${pkgs.curl}/bin/curl -fsS --max-time 5 "http://127.0.0.1:${toString cfg.port}/v1/models" 2>/dev/null)"; then
          for id in ${concatStringsSep " " (map escapeShellArg (attrNames catalog.models))}; do
            if ! printf '%s' "$models_json" | ${pkgs.jq}/bin/jq -e --arg id "$id" 'any(.data[]?; .id == $id)' >/dev/null; then
              needs_reload=1
              break
            fi
          done
        fi

        if [ "$needs_reload" -eq 1 ]; then
          echo "Restarting ${config.launchd.user.agents.llm-server.serviceConfig.Label} to sync catalog models..."
          /bin/launchctl kickstart -k "gui/$(id -u)/${config.launchd.user.agents.llm-server.serviceConfig.Label}" || true
        fi
      '';
    };
  };
}
