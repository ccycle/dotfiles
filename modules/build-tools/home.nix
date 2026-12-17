{ pkgs, ... }:

{
  home.packages = with pkgs; [
    cmake
    pkg-config
    protobuf
  ];
}
