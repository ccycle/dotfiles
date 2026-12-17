{ lib, ... }:
{
  options.custom.gpuWiredLimit = {
    enable = lib.mkEnableOption "setting iogpu.wired_limit_mb at boot so the GPU may wire all unified memory except reservedMB";

    reservedMB = lib.mkOption {
      type = lib.types.ints.positive;
      description = ''
        Unified memory, in MiB, kept outside the GPU wired budget for macOS
        and always-on services. The limit becomes hw.memsize minus this.
      '';
    };
  };
}
