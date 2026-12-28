{ project }:
# Preserve the distributor's pin for the real nh presenter. Only build the
# Keyveil executables the guest starts, with its own runtime environment.
project.packages.x86_64-linux.default.overrideAttrs (_: {
  cargoBuildFlags = [
    "--locked"
    "-p"
    "keyveil-cli"
    "--bin"
    "keyveil"
    "-p"
    "keyveil-daemon"
    "--bin"
    "keyveild"
    "-p"
    "keyveil-credentials"
    "--bin"
    "keyveil-ai-askpass"
    "--bin"
    "keyveil-sudo-source"
  ];
  postInstall = "";
})
