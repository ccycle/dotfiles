{ lib, ... }:
{
  system.activationScripts.postActivation.text = lib.mkAfter ''
    indexingEnabledVolumes() {
      { /usr/bin/mdutil -a -s || echo "warning: mdutil could not report every volume; continuing" >&2; } |
        /usr/bin/awk '/^\//{sub(/:$/, ""); volume=$0; next} /Indexing enabled\./{print volume}'
    }

    indexingEnabledVolumes | while IFS= read -r volume; do
      echo "disabling Spotlight indexing on $volume..." >&2
      /usr/bin/mdutil -i off "$volume" >&2 || true
    done

    indexingEnabledVolumes | while IFS= read -r volume; do
      echo "warning: Spotlight indexing is still enabled on $volume; continuing" >&2
    done
  '';
}
