{
  lib,
  rustPlatform,
  makeWrapper,
  runtimeLibraryPath,
  fontPaths,
  age-plugin-yubikey,
}:
let
  dialogs = rustPlatform.buildRustPackage {
    pname = "keyveil-age-dialogs";
    version = (builtins.fromTOML (builtins.readFile ../../Cargo.toml)).workspace.package.version;
    src = lib.fileset.toSource {
      root = ../..;
      fileset = lib.fileset.unions [
        ../../Cargo.toml
        ../../Cargo.lock
        ../../LICENSE
        ../../crates
        (lib.fileset.fileFilter (file: file.hasExt "rs" || file.name == "Cargo.toml") ../../plugin)
        ../../systemd
      ];
    };
    cargoLock = {
      lockFile = ../../Cargo.lock;
      outputHashes."rune-0.0.1" = "sha256-OvxY2V4a93JNwD0XG11O5oH7q+QPMhi4gRH4F5o54is=";
    };
    cargoBuildFlags = [
      "--locked"
      "-p"
      "keyveil-plugin-age"
    ];
    cargoTestFlags = [
      "--locked"
      "-p"
      "keyveil-plugin-age"
    ];
    postInstall = ''
      install -Dm644 LICENSE "$out/share/licenses/keyveil-plugin-age/LICENSE"
      install -Dm644 crates/overlay/assets/vendor/t3code.LICENSE "$out/share/licenses/keyveil-plugin-age/t3code/LICENSE"
      install -Dm644 crates/overlay/assets/lobe/LICENSE "$out/share/licenses/keyveil-plugin-age/lobe-icons/LICENSE"
      install -Dm644 crates/overlay/assets/rune/LICENSE "$out/share/licenses/keyveil-plugin-age/rune/LICENSE"
      ln -s ${fontPaths.licenses} "$out/share/licenses/keyveil-plugin-age/fonts"
    '';
  };
in
assert lib.assertMsg (
  age-plugin-yubikey.version == "0.6.0"
) "keyveil-plugin-age supports age-plugin-yubikey 0.6.0";
age-plugin-yubikey.overrideAttrs (old: {
  pname = "keyveil-plugin-age";
  cargoDeps = age-plugin-yubikey.cargoDeps;
  nativeBuildInputs = old.nativeBuildInputs ++ [ makeWrapper ];
  patches = (old.patches or [ ]) ++ [ ./dialogs.patch ];
  postPatch = (old.postPatch or "") + ''
    cp ${./bridge.rs} src/keyveil.rs
  '';
  postInstall = (old.postInstall or "") + ''
    test -x "$out/bin/age-plugin-yubikey"
    install -Dm755 ${dialogs}/bin/keyveil-plugin-age "$out/libexec/keyveil-plugin-age"
    wrapProgram "$out/libexec/keyveil-plugin-age" \
      --set-default KEYVEIL_FONT ${fontPaths.KEYVEIL_FONT} \
      --set-default KEYVEIL_CODE_FONT ${fontPaths.KEYVEIL_CODE_FONT} \
      --prefix LD_LIBRARY_PATH : "${runtimeLibraryPath}"
    mkdir -p "$out/share/licenses"
    ln -s ${dialogs}/share/licenses/keyveil-plugin-age "$out/share/licenses/"
  '';
  meta = old.meta // {
    description = "YubiKey plugin for age and agenix with Keyveil PIN and touch dialogs";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
  };
})
