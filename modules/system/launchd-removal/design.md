# Removing retired launchd services

nix-darwin's own removal loops compare `/run/current-system` with the new generation, but reloading `org.nixos.activate-system` repoints that link in the background before or while they run ([nix-darwin#1905](https://github.com/nix-darwin/nix-darwin/issues/1905)).
They are also omitted from the activation script once no user agent is left ([nix-darwin#1539](https://github.com/nix-darwin/nix-darwin/issues/1539)).
So this module removes retired services itself, before any launchd reload, and after nix-darwin's checks so that a rejected activation removes nothing.

It only removes what the previous generation declared.
It does not sweep unknown `org.nixos.*` plists, because the Nix installer owns some of that namespace.

Drop this module once the pinned nix-darwin reads the previous generation from a path fixed at the start of activation and always emits the user-agent loop.
