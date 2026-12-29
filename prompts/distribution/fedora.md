# Fedora

`ID=fedora` とバージョンを確認し、[AppImage 共通手順](appimage.md)に従ってください。以下から選んだ機能の不足分だけを `dnf info パッケージ名` で確認します。

| 用途 | パッケージ候補 |
| --- | --- |
| 表示と入力 | `libwayland-client`、`libxkbcommon`、`fontconfig`、`vulkan-loader` |
| 環境変数の引き継ぎ（`dbus-update-activation-environment`） | `dbus-tools` |
| FUSE での起動（`fusermount3`） | `fuse3` |
| [システムサービス起動](appimage.md#システムサービス起動のコンポジター)の Wayland ソケットの ACL 管理 | `acl` |
| Git | `git`、HTTPS には `ca-certificates` |
| GPG、既存の Pinentry | `gnupg2`、`gnupg2-gpg-agent`、`gnupg2-gpgconf`、`pinentry` |
| OpenPGP カード | `gnupg2-scdaemon` |
| SSH クライアントとエージェント | `openssh-clients` |
| sudo | `sudo` |
| YubiKey の管理ツール | `yubikey-manager` |
| PC/SC が必要な機能 | `pcsc-lite`、`pcsc-lite-ccid` |

[公式パッケージ検索](https://packages.fedoraproject.org/)で、対象リリースの [GnuPG の分割](https://packages.fedoraproject.org/pkgs/gnupg2/)も確認してください。Git HTTPS の `ca_file` には、[システムの CA バンドル](https://packages.fedoraproject.org/pkgs/ca-certificates/ca-certificates/)（例 `/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem`）の実在するパスを指定します。

DNF で管理する環境では、承認後に管理者権限で `dnf install パッケージ名...` を実行してください。
