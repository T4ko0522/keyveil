#!/bin/bash
# Run in the Debian release builder with the sources pinned by flake.lock.
set -euo pipefail
root=$PWD
bin=$root/target/release
bundle=$bin/plugins
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$bundle"/{lib,ssh/bin,age/{bin,libexec},pkcs11/bin,licenses}
KEYVEIL_SSH_PROGRAM=/usr/bin/ssh rustc --edition 2024 -O plugin/ssh/src/main.rs -o "$bundle/ssh/bin/ssh"
cargo build --locked --release -j2 -p keyveil-plugin-age -p keyveil-plugin-pkcs11 -p keyveil-plugin-pkcs11-ffi
install "$bin/keyveil-plugin-age" "$bundle/age/libexec/"
install "$bin/keyveil-plugin-pkcs11" "$bundle/pkcs11/bin/"
install "$bin/libkeyveil_plugin_pkcs11.so" "$bundle/lib/"
cp -r /sources/. "$work/"
chmod -R u+w "$work"
cd "$work/age"
# Use the same compiler as the release binaries, without downloading a second toolchain.
rm rust-toolchain.toml
patch -p1 < "$root/plugin/age/dialogs.patch"
cp "$root/plugin/age/bridge.rs" src/keyveil.rs
cargo build --locked --release -j2 --bin age-plugin-yubikey
install target/release/age-plugin-yubikey "$bundle/age/bin/"
cp LICENSE-* "$bundle/licenses/"
cd "$work/piv"
patch -p1 < "$root/plugin/pkcs11/piv.patch"
cp "$root/plugin/pkcs11/dialogs.h" tool/keyveil.h
printf '\ntarget_link_libraries(yubico-piv-tool -L%s/lib -lkeyveil_plugin_pkcs11)\n' "$bundle" >> tool/CMakeLists.txt
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DGENERATE_MAN_PAGES=OFF
cmake --build build -j2 --target yubico-piv-tool ykcs11_shared
install build/tool/yubico-piv-tool "$bundle/pkcs11/bin/"
cp -a build/lib/libykpiv.so* build/ykcs11/libykcs11.so* "$bundle/lib/"
cp COPYING "$bundle/licenses/yubico-piv-tool"
cd "$work/opensc"
patch -p1 < "$root/plugin/pkcs11/pkcs11.patch"
cp "$root/plugin/pkcs11/dialogs.h" src/tools/keyveil.h
printf '\npkcs11_tool_LDADD += -L%s/lib -lkeyveil_plugin_pkcs11\n' "$bundle" >> src/tools/Makefile.am
./bootstrap
./configure --disable-doc --disable-notify --disable-readline --disable-static --with-pkcs11-provider=opensc-pkcs11.so
make -j2
install src/tools/.libs/pkcs11-tool "$bundle/pkcs11/bin/"
cp -a src/libopensc/.libs/libopensc.so* "$bundle/lib/"
cp src/pkcs11/.libs/opensc-pkcs11.so "$bundle/lib/"
cp COPYING "$bundle/licenses/opensc"
multiarch=$(gcc -print-multiarch)
for lib in libpcsclite.so.1 libcrypto.so.3 libz.so.1; do
    cp -L "/usr/lib/$multiarch/$lib" "$bundle/lib/"
done
for pkg in libpcsclite1 libssl3 zlib1g; do
    cp "/usr/share/doc/$pkg/copyright" "$bundle/licenses/$pkg"
done
for tool in "$bundle"/pkcs11/bin/{yubico-piv-tool,pkcs11-tool} "$bundle"/lib/libykcs11.so; do
    patchelf --remove-rpath "$tool"
done
