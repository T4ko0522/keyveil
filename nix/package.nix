{
  lib,
  rustPlatform,
  makeWrapper,
  runtimeLibraryPath,
  fontPaths,
  systemd,
  gnupg,
  preview ? false,
}:
rustPlatform.buildRustPackage {
  pname = if preview then "keyveil-preview" else "keyveil";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
      ../skills
      ../integrations
      ../systemd
    ];
  };
  cargoLock = {
    lockFile = ../Cargo.lock;
    outputHashes."rune-0.0.1" = "sha256-smAEAbmFWEWqjvqgfVg3v9CiRpKtfXClRKFJaDcpuhs=";
  };
  nativeBuildInputs = [ makeWrapper ];
  cargoBuildFlags =
    if preview then
      [
        "-p"
        "keyveil-overlay"
        "--features"
        "rune-ui"
        "--bin"
        "keyveil-preview"
      ]
    else
      [
        "-p"
        "keyveil-cli"
        "-p"
        "keyveil-daemon"
        "-p"
        "keyveil-credentials"
      ];
  doCheck = false;
  postInstall = ''
    install -Dm644 crates/overlay/assets/lobe/LICENSE "$out/share/licenses/keyveil/lobe-icons/LICENSE"
    ln -s ${fontPaths.licenses} "$out/share/licenses/keyveil/fonts"
    for bin in "$out/bin/"*; do
      wrapProgram "$bin" \
        --set-default KEYVEIL_FONT ${fontPaths.KEYVEIL_FONT} \
        --set-default KEYVEIL_CODE_FONT ${fontPaths.KEYVEIL_CODE_FONT} \
        --prefix LD_LIBRARY_PATH : ${runtimeLibraryPath} --prefix PATH : ${
          lib.makeBinPath [
            systemd
            gnupg
          ]
        }
    done
  ''
  + lib.optionalString (!preview) ''
    install -Dm644 integrations/claude/settings.json "$out/share/keyveil/integrations/claude/settings.json"
    install -Dm644 integrations/opencode/keyveil.js "$out/share/keyveil/integrations/opencode/keyveil.js"
    install -Dm644 skills/keyveil-sudo/SKILL.md "$out/share/keyveil/skills/keyveil-sudo/SKILL.md"
    install -Dm644 systemd/keyveild.service "$out/lib/systemd/user/keyveild.service"
    sed -i "s|^ExecStart=keyveild$|ExecStart=$out/bin/keyveild|" "$out/lib/systemd/user/keyveild.service"
  '';
  meta.mainProgram = if preview then "keyveil-preview" else "keyveil";
}
