darwin-rebuild:
    .agents/skills/darwin-rebuild/scripts/darwin-rebuild.sh

update-gwq:
    nix flake lock --update-input gwq
    nix develop --command nix-update --flake .#gwq --version=skip

# Install repo-local git hooks (run once after cloning)
install-git-hooks:
    git config core.hooksPath hooks
