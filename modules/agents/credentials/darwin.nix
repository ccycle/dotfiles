{ lib, username, ... }:
{
  sops.secrets =
    lib.genAttrs
      [
        "agent-forgejo-token"
        "agent-github-write-pat"
        "agent-github-readonly-pat"
        "agent-bws-token"
        "agent-signing-key"
      ]
      (_: {
        sopsFile = ./secrets.yaml;
        owner = username;
        mode = "0400";
      });
}
