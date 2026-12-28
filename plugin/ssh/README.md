# 普段の ssh で接続完了を表示する

Home Manager で次の設定を有効にすると、`PATH` 上で Keyveil の `ssh` が優先される。

```nix
services.keyveil = {
  enable = true;
  settings.plugins.ssh.enable = true;
};
```

先に [SSH 用のサービス、接続先と鍵](../../docs/phase-5-credentials/credentials.md#ssh-の応答先)を設定する。Wayland の端末から `ssh [ユーザー@]別名` を実行すると、サービスが登録済みの接続先にログインし、認証後に完了を表示する。`-t`、`-l ユーザー`、`-p ポート` を指定できる。管理対象のログインはサービスや表示が使えない場合に失敗し、再試行しない。

プラグインは `ssh -G` で対話ログインかを判定する。次の呼び出しは元の OpenSSH にそのまま渡し、管理対象の鍵は使わない。

- Git ・ rsync などのリモートコマンド、端末以外の入出力、`-T`、`-F`、`-i` など対象外のオプション
- 既存の `LocalCommand`、`RemoteCommand`、`BatchMode yes` がある場合、`Match exec` が必要な場合や接続設定を判定できない場合
- Wayland 以外での起動や `SSH_ASKPASS_REQUIRE=never` の指定

`ssh-add` などでも Keyveil の入力画面を使う場合は、別途 [`sshAskpass`](../../docs/phase-6-desktop/desktop.md#home-manager-の個別設定) を有効にする。
