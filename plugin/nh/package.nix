{
  lib,
  rustPlatform,
  makeWrapper,
  runtimeLibraryPath,
  fontPaths,
  programs,
  nh,
  nix,
  gnupg,
  openssh,
  systemd,
}:
assert lib.assertMsg (nh.version == "4.5.2") "keyveil-plugin-nh supports nh 4.5.2";
rustPlatform.buildRustPackage {
  pname = "keyveil-plugin-nh";
  version = (builtins.fromTOML (builtins.readFile ../../Cargo.toml)).workspace.package.version;
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../Cargo.toml
      ../../Cargo.lock
      ../../LICENSE
      ../../crates
      ../../integrations/opencode/pre-tool-use.js
      ../../integrations/pi/pre-tool-use.js
      ../../plugin
      ../../systemd
    ];
  };
  cargoLock = {
    lockFile = ../../Cargo.lock;
    outputHashes."rune-0.0.1" = "sha256-OvxY2V4a93JNwD0XG11O5oH7q+QPMhi4gRH4F5o54is=";
  };
  env = programs // {
    KEYVEIL_NH_PROGRAM = "${nh}/bin/nh";
    KEYVEIL_NIX_PROGRAM = "${nix}/bin/nix";
  };
  nativeBuildInputs = [ makeWrapper ];
  cargoBuildFlags = [
    "--locked"
    "-p"
    "keyveil-plugin-nh"
    "--bins"
  ];
  doCheck = false;
  postInstall = ''
    test -x "$out/bin/nh"
    test -x "$out/bin/keyveil-nh"
    wrapProgram "$out/bin/keyveil-nh" \
      --set-default KEYVEIL_FONT ${fontPaths.KEYVEIL_FONT} \
      --set-default KEYVEIL_CODE_FONT ${fontPaths.KEYVEIL_CODE_FONT} \
      --prefix LD_LIBRARY_PATH : "${runtimeLibraryPath}" \
      --prefix PATH : ${
        lib.makeBinPath [
          gnupg
          openssh
          systemd
        ]
      }
    install -Dm644 LICENSE "$out/share/licenses/keyveil-plugin-nh/LICENSE"
    install -Dm644 crates/overlay/assets/vendor/t3code.LICENSE "$out/share/licenses/keyveil-plugin-nh/t3code/LICENSE"
    install -Dm644 crates/overlay/assets/lobe/LICENSE "$out/share/licenses/keyveil-plugin-nh/lobe-icons/LICENSE"
    install -Dm644 crates/overlay/assets/rune/LICENSE "$out/share/licenses/keyveil-plugin-nh/rune/LICENSE"
    ln -s ${fontPaths.licenses} "$out/share/licenses/keyveil-plugin-nh/fonts"
  '';
  meta = {
    description = "Optional Keyveil provider plugin for nh 4.5.2 on NixOS";
    homepage = "https://github.com/T4ko0522/keyveil";
    license = lib.licenses.asl20;
    mainProgram = "nh";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
  };
}
