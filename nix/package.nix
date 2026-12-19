{
  lib,
  rustPlatform,
  makeWrapper,
  wayland,
  libxkbcommon,
  vulkan-loader,
  fontconfig,
  fontPaths,
  systemd,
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
      ];
  doCheck = false;
  postInstall = ''
    install -Dm644 crates/overlay/assets/lobe/LICENSE "$out/share/licenses/keyveil/lobe-icons/LICENSE"
    ln -s ${fontPaths.licenses} "$out/share/licenses/keyveil/fonts"
    for bin in "$out/bin/"*; do
      wrapProgram "$bin" \
        --set-default KEYVEIL_FONT ${fontPaths.KEYVEIL_FONT} \
        --set-default KEYVEIL_CODE_FONT ${fontPaths.KEYVEIL_CODE_FONT} \
        --prefix LD_LIBRARY_PATH : ${
          lib.makeLibraryPath [
            wayland
            libxkbcommon
            vulkan-loader
            fontconfig
          ]
        } --prefix PATH : ${lib.makeBinPath [ systemd ]}
    done
  ''
  + lib.optionalString (!preview) ''
    install -Dm644 skills/keyveil-sudo/SKILL.md "$out/share/keyveil/skills/keyveil-sudo/SKILL.md"
    install -Dm644 systemd/keyveild.service "$out/lib/systemd/user/keyveild.service"
  '';
  meta.mainProgram = if preview then "keyveil-preview" else "keyveil";
}
