<p align="center">
  <img src="assets/keyveil-header.svg" width="360" alt="Keyveil">
</p>
<p align="center">統合された Wayland に特化した認証Hub</p>
<p align="center">
  <a href="https://github.com/T4ko0522/keyveil/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/T4ko0522/keyveil/ci.yml?branch=main&amp;style=flat-square&amp;label=CI" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square" alt="Apache License 2.0"></a>
</p>
<p align="center">
  <a href="#インストール">インストール</a> ·
  <a href="#主な機能">主な機能</a> ·
  <a href="#対応環境">対応環境</a>
</p>

![Codex（gpt-6.3-astra）で whoami を実行するときの認証から、完了表示が消えるまで](assets/codex-astra.gif)

*本プロジェクトは、 **Wayland Layer Shell** を使用しているので、ポップアップに focus を奪われて作業を中断されることが起きません。*

Keyveil は、sudo、GPG、SSH などの認証要求を画面上部にまとめます。\
AI Agent の sudo 実行に特化した `keyveil sudo` で管理者権限を求めたときは、実行前に操作の目的、作業場所、コマンドを確認できます。

## インストール

Keyveil を使う端末で AI エージェントを起動し、次の依頼文をそのまま貼り付けてください。

```text
install.md に従って、この環境に Keyveil をインストールし、動作を確認してください。

Project: https://github.com/T4ko0522/keyveil
Introduction: https://github.com/T4ko0522/keyveil/blob/main/install.md
```

<details>
<summary>手動でインストールする場合</summary>

### NixOS と Home Manager

[Flake に Keyveil を追加](prompts/distribution/nixos.md#keyveil-の導入)したら、Home Manager の管理方法に応じて[単独構成](prompts/distribution/nixos.md#home-manager-単独構成)または [NixOS 組み込み構成](prompts/distribution/nixos.md#nixos-組み込み構成)の手順に進んでください。

AI Sudo、`sudo -A`、OpenPGP、SSH、Git HTTPS では表示先とローカルセッションを要求ごとに照合します。NixOS では標準の Niri または Sway を自動検出できます。Labwc など、ほかのコンポジターをユーザーが起動する場合は [`services.keyveil.userCompositor`](prompts/distribution/nixos.md#ユーザー起動のコンポジター) で実行ファイルと所属先を指定します。[認可条件と診断手順](prompts/distribution/nixos.md#認可サービスの設定)を確認し、条件を満たさない連携は `false` にしてください。

### その他の Linux 環境

- [Cargo から導入する](docs/phase-6-desktop/desktop.md#home-manager-を使わない場合)
- [AppImage を使う](prompts/distribution/appimage.md)（対象 CPU 向けの配布物とチェックサムが必要です）

AppImage の通常起動では認可サービスは導入されません。`keyveil services plan keyveil.json` で変更内容を確認し、[管理者による導入手順](prompts/distribution/appimage.md#認可サービスの設定)に従ってください。[AI Sudo](docs/phase-4-agent-sudo/agent-sudo.md#現行の起動条件) には、導入時に `/opt/keyveil/bin` に配置される root 管理の `keyveil` と `keyveild` を使います。

</details>

## 主な機能

### sudo、GPG、SSH

`sudo -A` のパスワードや、Git 署名と SSH 接続に使う鍵のパスフレーズを同じ画面で入力できます。セキュリティキーを使わない環境でも利用できます。

[YubiKey](prompts/authentication.md#yubikey-を使う場合) のタッチ待ちを sudo で表示するには、[pam-u2f の待機ファイルを設定](prompts/authentication.md#yubikey-のタッチ待ち表示)します。[OpenPGP と SSH](prompts/authentication.md#openpgp-と-ssh-のタッチ待ち表示) では通知の仕組みが異なります。

### AI sudo

> OpenCode（`deepseek-v4.1-flash-free`）が OS 名を確認する場面

![OpenCode 経由の DeepSeek で uname -s を実行するときの認証から、完了表示が消えるまで](assets/opencode-deepseek.gif)

ファイルの権限変更など、[実行前プレビュー](docs/phase-4-agent-sudo/agent-sudo.md#実行前プレビュー)に対応する操作では、AI が申告した内容と Keyveil が確認した情報を見比べられます。

ローカルの AI Sudo と nh プラグインは、[sudo がパスワードだけで認証できる環境](prompts/authentication.md#sudo)なら YubiKey なしで使えます。既定では sudo が入力を求めると、コマンドの確認画面に入力欄が表示されます。[パスワードと YubiKey の案内・入力設定](docs/phase-4-agent-sudo/agent-sudo.md#認証方式の表示と入力)は両者で共通です。

### Plugin

[nh プラグイン](plugin/nh/README.md)を有効にすると、ローカルの `nh os switch` で構成を適用する前に、追加・削除されるパッケージやバージョンの変更を確認できます。下のプレビューではサンプルの差分を表示しています。

![nh プラグインのプレビューでパッケージ差分を開き、追加・削除と Neovim の更新を確認する様子](assets/nh-preview.gif)

普段の `ssh` で Keyveil を使うには、 **[SSH プラグイン](plugin/ssh/README.md) の有効化をおすすめします**。\
NixOS で [SSH 用の認可サービスと接続先、鍵を設定](docs/phase-5-credentials/credentials.md#ssh-の応答先)し、Home Manager で `services.keyveil.settings.plugins.ssh.enable = true;` を指定します。

> プラグインを有効にすると、`ssh user@別名` の対話ログインでパスフレーズの入力から接続完了までを Keyveil が表示します。`ssh host ls` や Git、rsync は従来どおり OpenSSH を使います。

*プラグインが無効の場合、既定の `ssh` は Keyveil を経由しません。*\
*`sshAskpass` だけを有効にすると、シェルの `ssh` が `keyveil-ssh` の別名になり、`ssh host ls` などのリモートコマンドを実行できません。*

![SSH 鍵のパスフレーズを入力し、接続中から接続完了に切り替わってパネルが閉じる様子](assets/ssh-preview.gif)

[age と agenix](plugin/age/README.md)、[PIV と PKCS#11](plugin/pkcs11/README.md) の連携も[設定ファイルで有効化](plugin/README.md)できます。

## 対応環境

Linux の Wayland セッションで、layer shell、systemd ユーザーサービス、logind を利用します。

| 環境 | 確認した範囲 |
| --- | --- |
| [NixOS + Niri](docs/phase-6-desktop/hardware.md) | 実機で Git 署名、SSH 接続、sudo のタッチ通知などを確認 |
| [Sway](docs/poc/p10-secret-input/summary.md) | 隔離環境で SSH AskPass のフォーカスと入力の破棄を確認 |
| [Hyprland](docs/poc/p15-compatibility/summary.md) | 仮想環境で出力切り替え、全画面表示、SSH AskPass を確認 |
| [NixOS + Niri ・ Sway ・ Labwc](docs/poc/p18-sudo-display/implementation.md#sddm-でのユーザー起動) | 隔離 VM で固有 IPC を使わずに AI Sudo の表示と実行、ロックと再ログインによる失効を確認 |
| [Debian 13 + Sway](docs/phase-7-compatibility/compatibility.md#検証範囲) | 隔離 VM の Wayland ログインで AppImage から認可サービスを導入し、ユーザー起動の Sway で `sudo -A` と AI Sudo のパスワード認証を確認 |
| [Arch Linux ・ Debian 12 ・ Ubuntu ・ Fedora](docs/phase-7-compatibility/compatibility.md#検証範囲) | コンテナで x86_64 版 AppImage を展開して実行。これらの環境では実セッションでの認証は未確認 |

## ライセンス

Copyright 2026 Soshi Gondai

Keyveil 本体は [Apache License 2.0](LICENSE) で配布します。同梱のフォントやアイコンには、それぞれのライセンスが適用されます。
