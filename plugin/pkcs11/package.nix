{
  lib,
  rustPlatform,
  makeWrapper,
  runtimeLibraryPath,
  fontPaths,
  runCommandCC,
  rustc,
  opensc,
  yubico-piv-tool,
}:
let
  cargoFlags = [
    "--locked"
    "-p"
    "keyveil-plugin-pkcs11"
    "-p"
    "keyveil-plugin-pkcs11-ffi"
  ];
  dialogs = rustPlatform.buildRustPackage {
    pname = "keyveil-pkcs11-dialogs";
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
    cargoBuildFlags = cargoFlags;
    cargoTestFlags = cargoFlags;
    postInstall = ''
      install -Dm644 LICENSE "$out/share/licenses/keyveil-plugin-pkcs11/LICENSE"
      install -Dm644 crates/overlay/assets/vendor/t3code.LICENSE "$out/share/licenses/keyveil-plugin-pkcs11/t3code/LICENSE"
      install -Dm644 crates/overlay/assets/lobe/LICENSE "$out/share/licenses/keyveil-plugin-pkcs11/lobe-icons/LICENSE"
      install -Dm644 crates/overlay/assets/rune/LICENSE "$out/share/licenses/keyveil-plugin-pkcs11/rune/LICENSE"
      ln -s ${fontPaths.licenses} "$out/share/licenses/keyveil-plugin-pkcs11/fonts"
    '';
  };
  piv = yubico-piv-tool.overrideAttrs (old: {
    patches = (old.patches or [ ]) ++ [ ./piv.patch ];
    postPatch = (old.postPatch or "") + ''
      cp ${./dialogs.h} tool/keyveil.h
      echo 'target_link_libraries(yubico-piv-tool ${dialogs}/lib/libkeyveil_plugin_pkcs11.so)' >> tool/CMakeLists.txt
    '';
  });
  pkcs11 = opensc.overrideAttrs (old: {
    patches = [ ./pkcs11.patch ] ++ (old.patches or [ ]);
    postPatch = (old.postPatch or "") + ''
      cp ${./dialogs.h} src/tools/keyveil.h
      echo 'pkcs11_tool_LDADD += ${dialogs}/lib/libkeyveil_plugin_pkcs11.so' >> src/tools/Makefile.am
    '';
  });
in
assert lib.assertMsg (opensc.version == "0.27.1") "keyveil-plugin-pkcs11 supports OpenSC 0.27.1";
assert lib.assertMsg (
  yubico-piv-tool.version == "2.7.3"
) "keyveil-plugin-pkcs11 supports yubico-piv-tool 2.7.3";
runCommandCC "keyveil-plugin-pkcs11-${dialogs.version}"
  {
    pname = "keyveil-plugin-pkcs11";
    inherit (dialogs) version;
    nativeBuildInputs = [
      makeWrapper
      rustc
    ];
    meta = {
      description = "Keyveil PIN and touch dialogs for PIV and PKCS#11 clients";
      license = lib.licenses.asl20;
      platforms = [
        "x86_64-linux"
        "aarch64-linux"
      ];
    };
  }
  ''
    mkdir -p "$out/bin" "$out/libexec" "$out/lib/keyveil" "$out/share"
    install -m755 ${dialogs}/bin/keyveil-plugin-pkcs11 "$out/libexec/"
    for client in ${piv}/bin/yubico-piv-tool ${pkcs11}/bin/pkcs11-tool; do
      name=$(basename "$client")
      install -m755 "$client" "$out/libexec/$name"
      makeWrapper "$out/libexec/$name" "$out/bin/$name" \
        --set-default KEYVEIL_FONT ${fontPaths.KEYVEIL_FONT} \
        --set-default KEYVEIL_CODE_FONT ${fontPaths.KEYVEIL_CODE_FONT} \
        --prefix LD_LIBRARY_PATH : "${dialogs}/lib:${runtimeLibraryPath}"
    done
    ln -s ${piv}/lib/libykcs11.so "$out/lib/keyveil/libykcs11.so"
    ln -s ${dialogs}/share/licenses "$out/share/licenses"
    "$out/bin/yubico-piv-tool" --version
    test -f "$out/lib/keyveil/libykcs11.so"
    rustc --edition 2024 --test ${./tests}/pkcs11_tool.rs -o check
    KEYVEIL_PIV_TOOL="$out/bin/yubico-piv-tool" KEYVEIL_PKCS11_TOOL="$out/bin/pkcs11-tool" ./check --ignored
  ''
