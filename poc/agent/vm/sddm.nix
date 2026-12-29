# Disposable, offscreen SDDM guest shared by the display probes.
{
  project,
  probeDir,
  desktop,
  modules,
}:
let
  inherit (project.inputs) nixpkgs;
  system = "x86_64-linux";
  shell = project.devShells.${system}.default;
  input = builtins.path {
    path = builtins.toPath probeDir;
    name = "keyveil-user-display-input";
  };
  machine = nixpkgs.lib.nixosSystem {
    inherit system;
    modules = [
      (import ../../microvm.nix { inherit project; })
      (
        { pkgs, lib, ... }:
        let
          # Keep the guest OS image reusable when only the staged binaries change.
          mountPoint = "/opt/keyveil-test";
          disk = pkgs.runCommand "keyveil-user-display.erofs" { } ''
            ${pkgs.erofs-utils}/bin/mkfs.erofs -L test-input -T 0 --all-root "$out" ${input}
          '';
          runtime = {
            inherit (shell) KEYVEIL_FONT KEYVEIL_CODE_FONT LD_LIBRARY_PATH;
            VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
          };
        in
        {
          networking.hostName = "keyveil-test";
          environment.etc."keyveil-microvm-test".text = "keyveil-test-v1\n";
          users.mutableUsers = false;
          users.allowNoPasswordLogin = true;
          users.users.fixture = {
            isNormalUser = true;
            uid = 1100;
          };
          _module.args.displayGuest = { inherit runtime mountPoint; };
          fileSystems.${mountPoint} = {
            device = "/dev/disk/by-label/test-input";
            fsType = "erofs";
            options = [ "ro" ];
          };
          # Niri skips software EGL devices. Let virtio-gpu expose virgl to the guest.
          microvm.qemu.machine = "q35";
          microvm.qemu.extraArgs = [
            "-drive"
            "if=none,id=probes,file=${disk},format=raw,read-only=on"
            "-device"
            "virtio-blk-pci,drive=probes"
            "-device"
            "virtio-gpu-gl-pci,xres=1280,yres=720"
            "-display"
            "sdl,gl=on"
            "-device"
            "virtio-keyboard-pci"
          ];
          # microvm.nix blacklists drm when QEMU's built-in graphics setup is off.
          boot.blacklistedKernelModules = lib.mkForce [ ];
          boot.kernelModules = [
            "virtio_gpu"
            "virtio_input"
          ];
          hardware.graphics.enable = true;
          services.gnome.gnome-keyring.enable = false;
          services.displayManager = {
            sddm.enable = true;
            sddm.wayland.enable = true;
            sddm.autoLogin.relogin = true;
            defaultSession = desktop;
            autoLogin = {
              enable = true;
              user = "fixture";
            };
          };
        }
      )
    ]
    ++ modules;
  };
  inherit (machine.pkgs) runCommand makeWrapper mesa;
in
# Render virgl offscreen in software, independent of the host desktop.
runCommand "keyveil-user-display-runner" { nativeBuildInputs = [ makeWrapper ]; } ''
  makeWrapper ${machine.config.microvm.declaredRunner}/bin/microvm-run "$out/bin/microvm-run" \
    --set SDL_VIDEODRIVER offscreen \
    --set SDL_VIDEO_DRIVER offscreen \
    --set LIBGL_ALWAYS_SOFTWARE 1 \
    --set LIBGL_DRIVERS_PATH ${mesa}/lib/dri \
    --set __EGL_VENDOR_LIBRARY_FILENAMES ${mesa}/share/glvnd/egl_vendor.d/50_mesa.json
''
