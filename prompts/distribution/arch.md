# Arch Linux

`ID=arch` を確認し、[AppImage 共通手順](appimage.md)に従ってください。以下から選んだ機能の不足分だけを `pacman -Si パッケージ名` で確認します。

| 用途 | パッケージ候補 |
| --- | --- |
| 表示と入力 | `wayland`、`libxkbcommon`、`fontconfig`、`vulkan-icd-loader` |
| 環境変数の引き継ぎ（`dbus-update-activation-environment`） | `dbus` |
| FUSE での起動（`fusermount3`） | `fuse3` |
| [システムサービス起動](appimage.md#システムサービス起動のコンポジター)の Wayland ソケットの ACL 管理 | `acl` |
| Git | `git`、HTTPS には `ca-certificates` |
| GPG、既存の Pinentry | `gnupg`、`pinentry` |
| SSH クライアントとエージェント | `openssh` |
| sudo | `sudo` |
| YubiKey の管理ツール | `yubikey-manager` |
| PC/SC が必要な機能 | `pcsclite`、`ccid` |

[公式パッケージ一覧](https://archlinux.org/packages/)で提供状況を確認し、承認後に管理者権限で `pacman -S --needed パッケージ名...` を実行してください。`pacman -Sy` 単独での更新は避け、更新が必要なら既存のシステム更新方針に従います。
