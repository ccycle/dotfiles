{ pkgs, osConfig, ... }:
let
  agentKey = ../../agents/credentials/id_ed25519_agent.pub;
  signer = key: ''ccycle713@gmail.com namespaces="git" ${builtins.readFile key}'';
in
{
  # The principal must be prefixed to the key, which is why a .pub itself
  # cannot serve as gpg.ssh.allowedSignersFile.
  xdg.configFile."git/allowed_signers".text = signer ./id_ed25519_signing.pub + signer agentKey;

  # Templated (included from modules/git/gitconfig) because the key path comes from sops-nix.
  xdg.configFile."git/user/gitconfig".enable = pkgs.stdenv.isDarwin;
  xdg.configFile."git/user/gitconfig".text = ''
    [user]
        signingKey = ${osConfig.sops.secrets.agent-signing-key.path}
  '';
}
