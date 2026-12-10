secretPaths: ''
  for sops_secret in ${builtins.concatStringsSep " " (map (p: ''"${p}"'') secretPaths)}; do
    sops_secret_waited=0
    until [ -e "$sops_secret" ]; do
      if [ "$sops_secret_waited" -ge 60 ]; then
        echo "ERROR: $sops_secret still missing after 60s; check that org.nixos.sops-install-secrets ran (sudo launchctl print system/org.nixos.sops-install-secrets)" >&2
        exit 1
      fi
      sleep 1
      sops_secret_waited=$((sops_secret_waited + 1))
    done
  done
''
