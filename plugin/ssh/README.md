# 普段の ssh で接続完了を表示する

Home Manager で次の設定を有効にすると、`PATH` 上で Keyveil の `ssh` が優先される。

```nix
services.keyveil = {
  enable = true;
  plugins.ssh.enable = true;
};
```

Wayland の端末で `ssh user@host` を実行すると、Keyveil は OpenSSH が AskPass に委ねた入力を受け付け、認証後に「接続完了」を表示する。`sshAskpass` の追加設定は不要。エイリアスや絶対パスで元の OpenSSH を起動すると、この連携は働かない。

接続前に OpenSSH の `ssh -G` で設定を確認し、この接続に限り専用の `LocalCommand` を使う。次の場合は引数と環境をそのまま OpenSSH に渡す。

- Git ・ rsync などのリモートコマンド、入出力のリダイレクト、`-T`、`-N`、`BatchMode yes` など、対話ログイン以外の呼び出し
- 既存の `LocalCommand` がある、`Match exec` を実行する必要がある、または接続設定を判定できない場合
- `SSH_ASKPASS_REQUIRE=never` を指定した場合や、起動時に `keyveild` に接続できない場合

`ssh-add` などでも Keyveil の入力画面を使う場合は、別途 [`sshAskpass`](../../docs/phase-6-desktop/desktop.md#home-manager-の個別設定) を有効にする。
