# Ubuntu

`ID=ubuntu` とバージョンを確認し、[AppImage 共通手順](appimage.md)の事前準備を実施してください。以下から選択機能に必要な未導入パッケージを選び、`apt-cache policy パッケージ名` で導入候補を確認してください。

| 用途 | パッケージ |
| --- | --- |
| FUSE 2 が必要な AppImage | Ubuntu 22.04 は `libfuse2`、24.04 は `libfuse2t64` |
| Git | `git` |
| GPG、既存の Pinentry | `gnupg`、`gpg-agent`、`pinentry-curses` |
| SSH クライアントとエージェント | `openssh-client` |
| sudo | `sudo` |
| YubiKey の管理ツール | `yubikey-manager` |
| PC/SC が必要な機能 | `pcscd`、`libccid` |

承認後、`apt update`、`apt install パッケージ名...` を管理者権限で実行してください。既存の GUI Pinentry があれば維持してください。他の Ubuntu バージョンでは対象リリースのパッケージ名を確認してください。候補がなければ対象リリースの Universe 提供状況を確認し、リポジトリ追加を変更案に含めてください。[公式パッケージ検索](https://packages.ubuntu.com/)と [AppImage の FUSE 案内](https://docs.appimage.org/user-guide/troubleshooting/fuse.html)を参照してください。
