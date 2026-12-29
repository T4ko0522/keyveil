# Ubuntu

`ID=ubuntu` とバージョンを確認し、[AppImage 共通手順](appimage.md)に従ってください。以下から選んだ機能の不足分だけを `apt-cache policy パッケージ名` で確認します。

| 用途 | パッケージ候補 |
| --- | --- |
| 表示と入力 | `libwayland-client0`、`libxkbcommon0`、`libfontconfig1`、`libvulkan1` |
| 環境変数の引き継ぎ（`dbus-update-activation-environment`） | `dbus-bin` |
| FUSE での起動（`fusermount3`） | `fuse3` |
| [システムサービス起動](appimage.md#システムサービス起動のコンポジター)の Wayland ソケットの ACL 管理 | `acl` |
| Git | `git`、HTTPS には `ca-certificates` |
| GPG、既存の Pinentry | `gnupg`、`gpg-agent`、`pinentry-curses` |
| OpenPGP カード | `scdaemon` |
| SSH クライアントとエージェント | `openssh-client` |
| sudo | `sudo-rs` または `sudo`（対象リリースの提供元を確認） |
| YubiKey の管理ツール | `yubikey-manager` |
| PC/SC が必要な機能 | `pcscd`、`libccid` |

[Ubuntu 25.10 以降では sudo-rs が既定](https://documentation.ubuntu.com/release-notes/26.04/summary-for-lts-users/#sudo-rs)です。使用中の `/usr/bin/sudo` と `-A` の対応を確認し、導入のために既定の実装を切り替えないでください。

[公式パッケージ検索](https://packages.ubuntu.com/)で対象リリースの提供状況を確認します。Universe の有効化が必要なら変更案に含めてください。承認後に管理者権限で `apt update`、`apt install パッケージ名...` を実行し、既存の GUI Pinentry は維持します。
