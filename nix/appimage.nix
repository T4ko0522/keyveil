{
  writeShellApplication,
  stdenv,
  fetchurl,
  squashfsTools,
  coreutils,
  binutils,
  gnugrep,
  fontPaths,
}:
let
  arch = stdenv.hostPlatform.uname.processor;
  runtime = fetchurl {
    url = "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-${arch}";
    sha256 =
      {
        x86_64 = "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d";
        aarch64 = "00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444";
      }
      .${arch};
  };
in
writeShellApplication {
  name = "keyveil-appimage";
  runtimeInputs = [
    coreutils
    squashfsTools
    binutils
    gnugrep
  ];
  text = ''
    bin=${"$"}{1:?Usage: keyveil-appimage DIRECTORY_WITH_LINUX_BINARIES}
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    app="$tmp/AppDir"
    for name in keyveil keyveild keyveil-gpg keyveil-ssh-keygen keyveil-pinentry keyveil-ssh keyveil-ssh-add \
        git-remote-keyveil keyveil-{ssh,git,sudo,ai}-askpass keyveil-{polkit,systemd}-agent \
        keyveil-services keyveil-display-connect keyveil-credential-broker keyveil-sudo-source keyveil-git-publish; do
      readelf -l "$bin/$name" | grep -E 'interpreter: /lib(64)?/ld-linux-${
        builtins.replaceStrings [ "_" ] [ "-" ] arch
      }\.so\.' >/dev/null || {
        echo "Expected a native ${arch} Linux binary: $bin/$name" >&2
        exit 1
      }
      install -Dm755 "$bin/$name" "$app/usr/bin/$name"
    done
    plugins="$bin/plugins"
    for tool in ssh/bin/ssh age/bin/age-plugin-yubikey age/libexec/keyveil-plugin-age \
        pkcs11/bin/{yubico-piv-tool,pkcs11-tool,keyveil-plugin-pkcs11}; do
      test -x "$plugins/$tool"
    done
    mkdir -p "$app/usr/libexec/keyveil"
    cp -r "$plugins" "$app/usr/libexec/keyveil/"
    install -m755 ${../packaging/appimage/AppRun} "$app/AppRun"
    install -m644 ${../packaging/appimage/keyveil.desktop} "$app/keyveil.desktop"
    install -m644 ${../assets/keyveil.svg} "$app/keyveil.svg"
    ln -s keyveil.svg "$app/.DirIcon"
    install -Dm644 ${fontPaths.KEYVEIL_FONT} "$app/usr/share/fonts/IBMPlexSansJP-Regular.ttf"
    install -Dm644 ${fontPaths.KEYVEIL_CODE_FONT} "$app/usr/share/fonts/OpenMono-Regular.ttf"
    install -Dm644 -t "$app/usr/share/licenses/fonts" ${fontPaths.licenses}/*
    install -Dm644 ${../LICENSE} "$app/usr/share/licenses/keyveil/LICENSE"
    install -Dm644 ${../crates/overlay/assets/vendor/t3code.LICENSE} "$app/usr/share/licenses/t3code/LICENSE"
    install -Dm644 ${../crates/overlay/assets/lobe/LICENSE} "$app/usr/share/licenses/lobe-icons/LICENSE"
    install -Dm644 ${../crates/overlay/assets/rune/LICENSE} "$app/usr/share/licenses/rune/LICENSE"
    image=Keyveil-${arch}.AppImage
    mksquashfs "$app" "$tmp/payload" -noappend -no-progress -all-root -comp zstd
    cat ${runtime} "$tmp/payload" > "$tmp/$image"
    chmod 755 "$tmp/$image"
    mv -T "$tmp/$image" "$image"
    sha256sum "$image" > "$image.sha256"
  '';
}
