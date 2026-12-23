# Fedora

`ID=fedora` とバージョンを確認し、[AppImage 共通手順](appimage.md)の事前準備を実施してください。以下から選択機能に必要な未導入パッケージを選び、`dnf info パッケージ名` で対象リリースの候補を確認してください。

| 用途 | パッケージ |
| --- | --- |
| FUSE 2 が必要な AppImage | `fuse`、`fuse-libs` |
| Git | `git` |
| GPG、既存の Pinentry | `gnupg2`、`pinentry` |
| SSH クライアントとエージェント | `openssh-clients` |
| sudo | `sudo` |
| YubiKey の管理ツール | `yubikey-manager` |
| PC/SC が必要な機能 | `pcsc-lite`、`pcsc-lite-ccid` |

承認後、`dnf install パッケージ名...` を管理者権限で実行してください。GnuPG はリリースによって分割されているため、`gpg-agent`、`gpgconf`、カードを使う場合の `scdaemon` を提供するパッケージも確認し、不足分だけ追加してください。[公式パッケージ検索](https://packages.fedoraproject.org/)と [fuse-libs](https://packages.fedoraproject.org/pkgs/fuse/fuse-libs/)、[GnuPG の分割](https://fedoraproject.org/wiki/Changes/Modular_GnuPG_Packaging)を参照してください。
