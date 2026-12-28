{ lib, ... }:
{
  system.activationScripts.postActivation.text = lib.mkAfter ''
    { /usr/bin/mdutil -a -s || echo "warning: mdutil could not report every volume; continuing" >&2; } |
      /usr/bin/awk '/^\//{sub(/:$/, ""); volume=$0; next} /Indexing enabled\./{print volume}' |
      while IFS= read -r volume; do
        echo "disabling Spotlight indexing on $volume..." >&2
        /usr/bin/mdutil -i off "$volume" >&2 ||
          echo "warning: could not disable Spotlight indexing on $volume; continuing" >&2
      done
  '';
}
