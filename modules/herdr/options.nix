{ lib, ... }:

{
  options.custom.herdr.top.envFile = lib.mkOption {
    type = lib.types.str;
    description = "Absolute path of a checked-out file that sets top_dir, top_kind and top_args for open-top.sh; linked out of store so edits apply without a rebuild.";
  };
}
