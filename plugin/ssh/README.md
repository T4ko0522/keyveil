# 普段の ssh で接続完了を表示する

先に [SSH 用のサービス、接続先と鍵](../../docs/phase-5-credentials/credentials.md#ssh-の応答先)を設定する。[AppImage](../../prompts/distribution/appimage.md#任意のプラグイン) では `[plugins]` に `ssh.enable = true` を指定して適用する。[Home Manager](../../prompts/distribution/nixos.md#home-manager-の連携設定) では次の設定で `PATH` 上の Keyveil の `ssh` を優先する。

```nix
services.keyveil = {
  enable = true;
  settings.plugins.ssh.enable = true;
};
```

Wayland の端末から `ssh [ユーザー@]別名` を実行すると、サービスが登録済みの接続先にログインし、認証後に完了を表示する。`-t`、`-l ユーザー`、`-p ポート` を指定できる。未登録の別名や登録内容と異なるユーザー・ポートは拒否される。管理対象のログインはサービスや表示が使えない場合に失敗し、再試行しない。

プラグインは `ssh -G` で対話ログインかを判定する。次の呼び出しは元の OpenSSH にそのまま渡し、管理対象の鍵は使わない。

- Git ・ rsync などのリモートコマンド、端末以外の入出力、`-T`、`-F`、`-i` など対象外のオプション
- 既存の `LocalCommand`、`RemoteCommand`、`BatchMode yes` がある場合、`Match exec` が必要な場合や接続設定を判定できない場合
- Wayland 以外での起動や `SSH_ASKPASS_REQUIRE=never` の指定

専用 agent に鍵を登録するときは `keyveil-ssh-add 鍵名` を使う。Home Manager で [`sshAskpass`](../../docs/phase-6-desktop/desktop.md#home-manager-の個別設定) を併用すると、`ssh-add` がこのコマンドのエイリアスになる。
