{
  lib,
  rustPlatform,
  rustc,
  plugins,
  bundledPlugins ? null,
  makeWrapper,
  runtimeLibraryPath,
  fontPaths,
  programs ? { },
  gnupg,
  openssh,
  polkit,
  glib,
  gcr_4,
  librsvg,
  systemd,
  preview ? false,
}:
let
  notificationIcon = "share/icons/hicolor/128x128/apps/keyveil.png";
  available = lib.optionals (!preview) ([ "ssh" ] ++ builtins.attrNames plugins);
  selected = if bundledPlugins == null then available else bundledPlugins;
  includes = lib.checkListOfEnum "Keyveil bundledPlugins" available selected (
    name: builtins.elem name selected
  );
in
rustPlatform.buildRustPackage {
  pname = if preview then "keyveil-preview" else "keyveil";
  version = (builtins.fromTOML (builtins.readFile ../Cargo.toml)).workspace.package.version;
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../LICENSE
      ../crates
      ../plugin
      ../skills
      ../integrations
      ../systemd
    ];
  };
  cargoLock = {
    lockFile = ../Cargo.lock;
    outputHashes."rune-0.0.1" = "sha256-OvxY2V4a93JNwD0XG11O5oH7q+QPMhi4gRH4F5o54is=";
  };
  nativeBuildInputs = [ makeWrapper ];
  env =
    programs
    // lib.optionalAttrs (includes "nh") {
      KEYVEIL_NH_PRESENTER = "${plugins.nh}/bin/.keyveil-nh-wrapped";
    }
    // lib.optionalAttrs (!preview) {
      KEYVEIL_NOTIFICATION_ICON_URI = "file://${placeholder "out"}/${notificationIcon}";
    };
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
    test -s ${fontPaths.KEYVEIL_FONT}
    test -s ${fontPaths.KEYVEIL_CODE_FONT}
    install -Dm644 LICENSE "$out/share/licenses/keyveil/LICENSE"
    install -Dm644 crates/overlay/assets/vendor/t3code.LICENSE "$out/share/licenses/keyveil/t3code/LICENSE"
    install -Dm644 crates/overlay/assets/lobe/LICENSE "$out/share/licenses/keyveil/lobe-icons/LICENSE"
    install -Dm644 crates/overlay/assets/rune/LICENSE "$out/share/licenses/keyveil/rune/LICENSE"
    ln -s ${fontPaths.licenses} "$out/share/licenses/keyveil/fonts"
    for bin in "$out/bin/"*; do
      # Socket activation needs no desktop graphics or command search paths.
      if [ "$bin" = "$out/bin/keyveil-display-connect" ]; then continue; fi
      extraLibs=""
      if [ "$bin" = "$out/bin/keyveil-polkit-agent" ]; then
        extraLibs=":${
          lib.makeLibraryPath [
            polkit
            glib
          ]
        }"
      fi
      if [ "$bin" = "$out/bin/keyveil-keyring" ]; then
        extraLibs=":${lib.makeLibraryPath [ gcr_4 ]}"
      fi
      wrapProgram "$bin" \
        --set-default KEYVEIL_FONT ${fontPaths.KEYVEIL_FONT} \
        --set-default KEYVEIL_CODE_FONT ${fontPaths.KEYVEIL_CODE_FONT} \
        --prefix LD_LIBRARY_PATH : "${runtimeLibraryPath}$extraLibs" --prefix PATH : ${
          lib.makeBinPath [
            gnupg
            openssh
            systemd
          ]
        }
    done
  ''
  + lib.optionalString (!preview) ''
    for program in keyveil keyveild keyveil-display-connect git-remote-keyveil keyveil-git-publish keyveil-credential-broker keyveil-sudo-source keyveil-gpg keyveil-ssh-add keyveil-ssh-keygen keyveil-pinentry keyveil-ssh keyveil-ssh-sudo keyveil-keyring keyveil-{ssh,git,sudo,ai}-askpass keyveil-{polkit,systemd}-agent; do
      test -x "$out/bin/$program" || { echo "missing $program" >&2; exit 1; }
    done
    bundle="$out/libexec/keyveil/plugins"
    mkdir -p "$bundle"
    ${lib.optionalString (includes "ssh") ''
      mkdir -p "$bundle/ssh/bin"
      KEYVEIL_SSH_PROGRAM=${openssh}/bin/ssh KEYVEIL_SSH_WRAPPER="$out/bin/keyveil-ssh" \
        ${rustc}/bin/rustc --edition 2024 -C opt-level=2 plugin/ssh/src/main.rs -o "$bundle/ssh/bin/ssh"
    ''}
    ${lib.concatMapStrings (name: ''
      ln -s ${plugins.${name}} "$bundle/${name}"
    '') (builtins.filter includes (builtins.attrNames plugins))}
    install -Dm644 integrations/claude/settings.json "$out/share/keyveil/integrations/claude/settings.json"
    sed -i "s|keyveil claude-hook|$out/bin/keyveil claude-hook|g" "$out/share/keyveil/integrations/claude/settings.json"
    install -Dm644 integrations/opencode/keyveil.js "$out/share/keyveil/integrations/opencode/keyveil.js"
    substitute integrations/opencode/pre-tool-use.js "$out/share/keyveil/integrations/opencode/keyveil-pre-tool-use.js" \
      --replace-fail __KEYVEIL_EXECUTABLE__ "$out/bin/keyveil"
    install -Dm644 skills/keyveil-sudo/SKILL.md "$out/share/keyveil/skills/keyveil-sudo/SKILL.md"
    install -Dm644 ${../assets/keyveil.svg} "$out/share/icons/hicolor/scalable/apps/keyveil.svg"
    # Notification servers may lack both the Nix icon search path and an SVG loader.
    mkdir -p "$(dirname "$out/${notificationIcon}")"
    ${lib.getExe' librsvg "rsvg-convert"} --width 128 --height 128 ${../assets/keyveil.svg} -o "$out/${notificationIcon}"
    install -Dm644 systemd/keyveild.service "$out/lib/systemd/user/keyveild.service"
    sed -i \
      -e "s|^ExecStart=keyveild$|ExecStart=$out/bin/keyveild|" \
      -e "s|^ExecReload=systemd-run |ExecReload=${systemd}/bin/systemd-run |" \
      -e "s| -- keyveild | -- $out/bin/keyveild |" \
      "$out/lib/systemd/user/keyveild.service"
  '';
  meta = {
    description =
      if preview then
        "Preview the Keyveil authentication overlay"
      else
        "Unified authentication overlay for Wayland";
    homepage = "https://github.com/T4ko0522/keyveil";
    license = lib.licenses.asl20;
    mainProgram = if preview then "keyveil-preview" else "keyveil";
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
  };
}
