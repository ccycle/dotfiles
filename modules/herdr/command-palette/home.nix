{ inputs, system, ... }:
{
  home.packages = [ inputs.self.packages.${system}.herdr-command-palette ];
}
