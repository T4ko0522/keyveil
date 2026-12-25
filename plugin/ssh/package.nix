{
  lib,
  stdenv,
  rustc,
  openssh,
  keyveil,
}:
stdenv.mkDerivation {
  pname = "keyveil-plugin-ssh";
  version = (builtins.fromTOML (builtins.readFile ../../Cargo.toml)).workspace.package.version;

  dontUnpack = true;
  nativeBuildInputs = [ rustc ];
  KEYVEIL_SSH_PROGRAM = "${openssh}/bin/ssh";
  KEYVEIL_SSH_WRAPPER = "${keyveil}/bin/keyveil-ssh";

  buildPhase = ''
    runHook preBuild
    rustc --edition 2024 -C opt-level=2 ${./src/main.rs} -o ssh
    runHook postBuild
  '';
  installPhase = ''
    runHook preInstall
    install -Dm755 ssh "$out/bin/ssh"
    runHook postInstall
  '';

  meta = {
    description = "Optional Keyveil wrapper for OpenSSH";
    homepage = "https://github.com/T4ko0522/keyveil";
    license = lib.licenses.asl20;
    mainProgram = "ssh";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
  };
}
