# Arch Linux

`ID=arch` を確認し、[AppImage 共通手順](appimage.md)の事前準備を実施してください。以下から選択機能に必要な未導入パッケージを選び、`pacman -Si パッケージ名` で確認してください。

| 用途 | パッケージ |
| --- | --- |
| FUSE 2 が必要な AppImage | `fuse2` |
| Git | `git` |
| GPG、既存の Pinentry | `gnupg`、`pinentry` |
| SSH クライアントとエージェント | `openssh` |
| sudo | `sudo` |
| YubiKey の管理ツール | `yubikey-manager` |
| PC/SC が必要な機能 | `pcsclite`、`ccid` |

承認後、`pacman -S --needed パッケージ名...` を管理者権限で実行してください。パッケージデータベースだけを更新する `pacman -Sy` は使わず、更新が必要なら既存のシステム更新方針に従ってください。[公式パッケージ一覧](https://archlinux.org/packages/)と [fuse2](https://archlinux.org/packages/extra/x86_64/fuse2/)を参照してください。
