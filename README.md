<p align="center">
  <img src="assets/keyveil-header.svg" width="360" alt="Keyveil">
</p>
<p align="center">Wayland 向けの認証ハブ</p>
<p align="center">
  <a href="https://github.com/T4ko0522/keyveil/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/T4ko0522/keyveil/ci.yml?branch=main&amp;style=flat-square&amp;label=CI" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue?style=flat-square" alt="Apache License 2.0"></a>
</p>
<p align="center">
  <a href="#インストール">インストール</a> ·
  <a href="#主な機能">主な機能</a> ·
  <a href="#対応環境">対応環境</a> ·
  <a href="docs/README.md">開発ドキュメント</a>
</p>

![Codex（gpt-6.3-astra）で whoami を実行するときの認証から、完了表示が消えるまで](assets/codex-astra.gif)

Keyveil は、sudo、GPG、SSH などの認証要求を画面上部にまとめます。パネルの表示時にはキーボードのフォーカスを要求しません。入力するときは入力欄をクリックするか、[ショートカットから `keyveil focus` を呼び出します](prompts/compositor/common.md#導入後の自動起動とフォーカス)。

AI エージェントが `keyveil sudo` で管理者権限を求めたときは、実行前に操作の目的、作業場所、コマンドを確認できます。

## インストール

Keyveil を使う端末で AI エージェントを起動し、次の依頼文を貼り付けてください。特定のリビジョンを導入する場合は、その版の [install.md](install.md) を指定します。

```text
install.md に従って、この環境に Keyveil をインストールし、動作を確認してください。

Project: https://github.com/T4ko0522/keyveil
Introduction: https://github.com/T4ko0522/keyveil/blob/main/install.md
```

<details>
<summary>手動でインストールする場合</summary>

### NixOS と Home Manager

[Flake に Keyveil を追加](prompts/distribution/nixos.md#keyveil-の導入)したら、Home Manager の管理方法に応じて[単独構成](prompts/distribution/nixos.md#home-manager-単独構成)または [NixOS 組み込み構成](prompts/distribution/nixos.md#nixos-組み込み構成)の手順に進んでください。

標準の Niri または Sway の片方だけが有効なら、NixOS モジュールが認可用の表示先を自動設定します。両方が有効な場合や Labwc などをユーザーが起動する場合は、[`services.keyveil.userCompositor`](prompts/distribution/nixos.md#ユーザー起動のコンポジター) で実行ファイルと所属先を指定します。

### その他の Linux 環境

- [AppImage を使う](prompts/distribution/appimage.md)（公式 CI は x86_64 向けの本体とチェックサムを作成します）
- [Cargo からユーザーサービスを導入する](docs/phase-6-desktop/desktop.md#home-manager-を使わない場合)

認可サービスは管理者が別途導入します。AppImage では `keyveil services plan keyveil.json` で[配置されるファイル](prompts/distribution/appimage.md#計画の確認と導入)を確認してください。[AI Sudo](docs/phase-4-agent-sudo/agent-sudo.md#現行の起動条件) には管理者が配置した `/opt/keyveil/bin/keyveil` と、同じ場所の `keyveild` を使います。

</details>

## 主な機能

### sudo、GPG、SSH、Git

`sudo -A` のパスワードや、Git 署名と SSH 接続に使う鍵のパスフレーズを同じ画面で入力できます。[Git HTTPS](docs/phase-6-desktop/desktop.md#git-https-の認証先) は管理者が登録した URL に対応します。セキュリティキーは任意です。

[YubiKey](prompts/authentication.md#yubikey-を使う場合) のタッチ待ちを sudo で表示するには、[pam-u2f の待機ファイルを設定](prompts/authentication.md#yubikey-のタッチ待ち表示)します。[OpenPGP と SSH](prompts/authentication.md#openpgp-と-ssh-のタッチ待ち表示) では通知の仕組みが異なります。

[Polkit とシステム全体のパスワード要求](docs/phase-6-desktop/desktop.md#home-manager-の個別設定)、[GNOME Keyring（GCR 4）](docs/phase-11-desktop-auth/desktop-auth.md#導入と復旧)も Home Manager で個別に有効化できます。

### AI Sudo

> OpenCode（`deepseek-v4.1-flash-free`）が OS 名を確認する場面

![OpenCode 経由の DeepSeek で uname -s を実行するときの認証から、完了表示が消えるまで](assets/opencode-deepseek.gif)

ファイルの権限変更など、[実行前プレビュー](docs/phase-4-agent-sudo/agent-sudo.md#実行前プレビュー)に対応する操作では、AI が申告した内容と Keyveil が確認した情報を見比べられます。

ローカルの AI Sudo と nh プラグインは、[sudo がパスワードだけで認証できる環境](prompts/authentication.md#sudo)なら YubiKey なしで使えます。既定では sudo が入力を求めると、コマンドの確認画面に入力欄が表示されます。[パスワードと YubiKey の案内・入力設定](docs/phase-4-agent-sudo/agent-sudo.md#認証方式の表示と入力)は両者で共通です。

[実行前フック](docs/phase-10-agent-integration/agents.md#連携のセットアップ)は Claude Code、Codex、OpenCode、Pi に対応します。[MCP](docs/phase-12-remote/remote.md#mcp-サーバー) はローカル実行専用で、既定では無効です。[SSH 先での実行](docs/phase-12-remote/remote.md#本体の使い方)には両端に同じ版の `keyveil-ssh-sudo` が必要です。

### プラグイン

NixOS で [nh プラグイン](plugin/nh/README.md)を有効にすると、ローカルの `nh os switch` で構成を適用する前に、追加・削除されるパッケージやバージョンの変更を確認できます。下のプレビューではサンプルの差分を表示しています。

![nh プラグインのプレビューでパッケージ差分を開き、追加・削除と Neovim の更新を確認する様子](assets/nh-preview.gif)

普段の `ssh` で Keyveil を使うには、[SSH 用の認可サービスと接続先、鍵を設定](docs/phase-5-credentials/credentials.md#ssh-の応答先)し、[SSH プラグイン](plugin/ssh/README.md)を有効にします。Home Manager では `services.keyveil.settings.plugins.ssh.enable = true;` を指定します。

登録済みの別名への対話ログインでは、パスフレーズの入力から接続完了までを Keyveil が表示します。`ssh host ls` や Git、rsync は従来どおり OpenSSH を使います。`sshAskpass` だけを有効にした場合は、シェルの `ssh` が `keyveil-ssh` の別名になり、リモートコマンドは実行できません。

![SSH 鍵のパスフレーズを入力し、接続中から接続完了に切り替わってパネルが閉じる様子](assets/ssh-preview.gif)

[age と agenix](plugin/age/README.md)、[PIV と PKCS#11](plugin/pkcs11/README.md) の連携も[設定ファイルで有効化](plugin/README.md)できます。

## 対応環境

Linux の Wayland セッションで、layer shell、systemd ユーザーサービス、logind を利用します。AI Sudo には時刻付きの表示通知（`wp_presentation`）も必要です。

ローカルの AI Sudo、`sudo -A`、OpenPGP、SSH、Git HTTPS には [NixOS](prompts/distribution/nixos.md#認可サービスの設定) または [AppImage](prompts/distribution/appimage.md#認可サービスの設定) で管理者が導入する認可サービスが必要です。要求ごとに[表示先とログインセッション](prompts/compositor/common.md#認可サービスを使う場合)を照合します。

リリースタグ `v0.1.0` と `v0.1.1` の AppImage は、ユーザー起動のコンポジターとの照合と AI Sudo のパスワード入力に未対応です。

| 環境 | 確認した範囲 |
| --- | --- |
| [NixOS + Niri ・ Sway ・ Labwc](docs/poc/p18-sudo-display/implementation.md#sddm-でのユーザー起動) | 隔離 VM で固有 IPC を使わずに AI Sudo の表示と実行、ロックと再ログインによる失効を確認 |
| [Debian 13 + Sway](docs/phase-7-compatibility/compatibility.md#検証範囲) | 隔離 VM でローカルビルドの AppImage から認可サービスを導入し、ユーザー起動の Sway で `sudo -A` と AI Sudo のパスワード認証を確認 |
| [Arch Linux ・ Debian 12 ・ Ubuntu ・ Fedora](docs/phase-7-compatibility/compatibility.md#検証範囲) | コンテナで x86_64 版 AppImage を展開して実行。これらの環境では実セッションでの認証は未確認 |

認可サービスへの移行前には、[NixOS + Niri の実機](docs/phase-6-desktop/hardware.md)で Git 署名、SSH 接続、sudo のタッチ通知を確認しました。[Sway](docs/poc/p10-secret-input/summary.md) と [Hyprland](docs/poc/p15-compatibility/summary.md) では隔離環境で SSH AskPass を検証しました。

## ライセンス

Copyright 2026 Soshi Gondai

Keyveil 本体は [Apache License 2.0](LICENSE) で配布します。同梱のフォントやアイコンには、それぞれのライセンスが適用されます。
