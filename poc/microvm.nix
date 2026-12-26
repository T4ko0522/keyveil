{ project }:
{ lib, ... }:
{
  imports = [ project.inputs.microvm.nixosModules.microvm ];
  system.stateVersion = "26.11";
  networking.useDHCP = false;
  nix.enable = false;
  # Each run boots its own writable root over a read-only store image.
  microvm = {
    hypervisor = "qemu";
    vcpu = lib.mkDefault 2;
    mem = lib.mkDefault 1536;
    interfaces = [ ];
    shares = [ ];
    volumes = [ ];
    storeDiskErofsFlags = [ "-zlz4" ];
    storeDiskDirect = false;
    qemu.extraArgs = [
      "-nic"
      "none"
    ];
  };
}
