{ inputs, system, ... }:
{
  home.packages = [ inputs.self.packages.${system}.gwq ];
}
